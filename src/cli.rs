use std::ffi::OsString;
use std::fs::File;
use std::io::{self, IsTerminal, Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use crate::{
    Auth, BodyFormat, ClientOptions, Collection, Environment, Header, MAX_REQUEST_BYTES, Request,
    Response, execute,
};
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use clap::{Args, CommandFactory, FromArgMatches, Parser, Subcommand};

#[derive(Parser)]
#[command(
    version,
    about = "Send HTTP API requests from the desktop or terminal",
    after_help = "Examples:\n  awz desktop\n  awz GET http://127.0.0.1:8000/status.json --json\n  awz request POST http://127.0.0.1:8000/items --json-body '{\"name\":\"ApiWiz\"}'\n  awz run collection.json example --env environment.json"
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Open the desktop client
    #[command(visible_alias = "gui")]
    Desktop,
    /// Send an HTTP request (the `request` word can be omitted)
    Request {
        method: String,
        url: String,
        /// Add a request query parameter (repeatable)
        #[arg(short = 'q', long, value_name = "NAME=VALUE", value_parser = query_pair)]
        query: Vec<Header>,
        /// Add a request header (repeatable)
        #[arg(short = 'H', long, value_name = "NAME:VALUE", value_parser = header_pair)]
        header: Vec<Header>,
        /// Send a text request body
        #[arg(long, value_name = "TEXT", conflicts_with_all = ["json_body", "body_file"])]
        data: Option<String>,
        /// Send a validated JSON request body
        #[arg(long, value_name = "JSON", conflicts_with = "body_file")]
        json_body: Option<String>,
        /// Read a UTF-8 request body from a file
        #[arg(long, value_name = "PATH")]
        body_file: Option<PathBuf>,
        /// Resolve a bearer token from this variable
        #[arg(long, value_name = "VAR", conflicts_with_all = ["basic_user_env", "basic_password_env"])]
        bearer_env: Option<String>,
        /// Resolve a Basic authentication username from this variable
        #[arg(long, value_name = "VAR", requires = "basic_password_env")]
        basic_user_env: Option<String>,
        /// Resolve a Basic authentication password from this variable
        #[arg(long, value_name = "VAR", requires = "basic_user_env")]
        basic_password_env: Option<String>,
        #[command(flatten)]
        options: Options,
    },
    /// Run a named request from a JSON collection
    Run {
        collection: PathBuf,
        name: String,
        #[command(flatten)]
        options: Options,
    },
}

#[derive(Args)]
struct Options {
    /// Load variables from a JSON environment file
    #[arg(long, value_name = "PATH")]
    env: Option<PathBuf>,
    /// Allow a specifically named process variable to be used in the request (repeatable)
    #[arg(long, value_name = "VAR")]
    allow_env: Vec<String>,
    /// Bound the complete request in seconds
    #[arg(long, default_value_t = 30, value_parser = clap::value_parser!(u64).range(1..=300))]
    timeout: u64,
    /// Limit captured response bytes (up to 32 MiB)
    #[arg(long, default_value_t = 4 * 1024 * 1024)]
    max_body_bytes: usize,
    /// Emit one JSON response envelope
    #[arg(long)]
    json: bool,
}

#[doc(hidden)]
pub fn run_cli() -> ExitCode {
    let mut args: Vec<OsString> = std::env::args_os().collect();
    if let Some(program) = args.first_mut() {
        match Path::new(&program).file_name() {
            Some(name) if name.eq_ignore_ascii_case("ewz-cli") => *program = "awz".into(),
            Some(name) if name.eq_ignore_ascii_case("ewz-cli.exe") => *program = "awz.exe".into(),
            _ => {}
        }
    }
    let command_name = match args.first().and_then(|arg| Path::new(arg).file_stem()) {
        Some(stem)
            if ["apiwiz", "apiwiz-desktop"]
                .iter()
                .any(|name| stem.eq_ignore_ascii_case(name)) =>
        {
            "apiwiz"
        }
        _ => "awz",
    };
    let mut command = Cli::command().name(command_name);
    let matches = command
        .try_get_matches_from_mut(args_with_request(args))
        .unwrap_or_else(|error| error.exit());
    let cli = Cli::from_arg_matches(&matches).unwrap_or_else(|error| error.exit());
    match run(cli.command, command) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            // Errors can quote text from a collection file. Keep them on one line.
            let message = escape_controls(&format!("{error:#}"))
                .replace('\n', "\\n")
                .replace('\t', "\\t");
            let _ = writeln!(io::stderr().lock(), "{command_name}: {message}");
            ExitCode::FAILURE
        }
    }
}

fn args_with_request(mut args: Vec<OsString>) -> Vec<OsString> {
    if let Some(first) = args.get(1).and_then(|arg| arg.to_str())
        && !first.starts_with('-')
        && !matches!(first, "request" | "run" | "desktop" | "gui" | "help")
    {
        args.insert(1, "request".into());
    }
    args
}

fn run(command: Option<Command>, mut _cli: clap::Command) -> Result<()> {
    let (request, options) = match command {
        Some(Command::Request {
            method,
            url,
            query,
            header,
            data,
            json_body,
            body_file,
            bearer_env,
            basic_user_env,
            basic_password_env,
            mut options,
        }) => {
            let auth = match (bearer_env, basic_user_env, basic_password_env) {
                (Some(token_var), _, _) => {
                    options.allow_env.push(token_var.clone());
                    Auth::BearerEnv { token_var }
                }
                (_, Some(username_var), Some(password_var)) => {
                    options
                        .allow_env
                        .extend([username_var.clone(), password_var.clone()]);
                    Auth::BasicEnv {
                        username_var,
                        password_var,
                    }
                }
                _ => Auth::None,
            };
            let body_format = if json_body.is_some() {
                BodyFormat::Json
            } else {
                BodyFormat::Text
            };
            let body = match body_file {
                Some(path) => Some(read_body_file(&path)?),
                None => json_body.or(data),
            };
            (
                Request {
                    method: method.to_ascii_uppercase(),
                    url,
                    query,
                    headers: header,
                    body,
                    body_format,
                    auth,
                },
                options,
            )
        }
        Some(Command::Run {
            collection,
            name,
            options,
        }) => {
            let template = Collection::load(&collection)?
                .requests
                .into_iter()
                .find(|item| item.name == name)
                .with_context(|| format!("collection does not contain a request named {name:?}"))?;
            (template.request, options)
        }
        Some(Command::Desktop) => return run_desktop(),
        None => {
            #[cfg(feature = "desktop")]
            return run_desktop();
            #[cfg(not(feature = "desktop"))]
            {
                _cli.print_help()?;
                return Ok(());
            }
        }
    };
    let mut environment = options
        .env
        .map(Environment::load)
        .transpose()?
        .unwrap_or_default();
    for name in &options.allow_env {
        environment.import_process_variable(name)?;
    }
    let response = execute(
        &request,
        &environment,
        ClientOptions {
            timeout: Duration::from_secs(options.timeout),
            max_body_bytes: options.max_body_bytes,
        },
    )?;
    let stdout = io::stdout();
    let terminal = stdout.is_terminal();
    match print_response(&mut stdout.lock(), &response, options.json, terminal) {
        Err(error) if broken_pipe(&error) => Ok(()),
        result => result,
    }
}

#[cfg(feature = "desktop")]
fn run_desktop() -> Result<()> {
    crate::desktop::run()
        .map_err(|error| anyhow::anyhow!("could not open the desktop window: {error}"))
}

#[cfg(not(feature = "desktop"))]
fn run_desktop() -> Result<()> {
    anyhow::bail!("this build does not include the desktop client")
}

fn query_pair(value: &str) -> Result<Header, String> {
    let (name, value) = value.split_once('=').ok_or("expected NAME=VALUE")?;
    if name.is_empty() {
        return Err("query parameter names must not be empty".into());
    }
    Ok(Header {
        name: name.into(),
        value: value.into(),
    })
}

fn header_pair(value: &str) -> Result<Header, String> {
    let (name, value) = value.split_once(':').ok_or("expected NAME:VALUE")?;
    if name.trim().is_empty() {
        return Err("header names must not be empty".into());
    }
    Ok(Header {
        name: name.trim().into(),
        value: value.trim_start().into(),
    })
}

fn read_body_file(path: &Path) -> Result<String> {
    let mut body = Vec::new();
    File::open(path)
        .with_context(|| format!("could not open {}", path.display()))?
        .take(MAX_REQUEST_BYTES as u64 + 1)
        .read_to_end(&mut body)?;
    ensure!(
        body.len() <= MAX_REQUEST_BYTES,
        "request body file exceeds 32 MiB"
    );
    String::from_utf8(body).context("request body file must contain UTF-8 text")
}

fn print_response(
    out: &mut impl Write,
    response: &Response,
    json: bool,
    terminal: bool,
) -> Result<()> {
    if json {
        let body = response.body_text();
        let mut envelope = serde_json::json!({
            "status": response.status,
            "url": response.url,
            "headers": response.headers,
            "body": body,
            "body_bytes": response.body.len(),
            "elapsed_ms": response.elapsed_ms,
            "truncated": response.truncated,
        });
        if matches!(body, std::borrow::Cow::Owned(_)) {
            envelope["body_base64"] = serde_json::Value::String(STANDARD.encode(&response.body));
        }
        let mut encoded = serde_json::to_string(&envelope)?;
        // JSON leaves these controls literal. The escaped form decodes to the same text.
        if terminal && encoded.contains(char::is_control) {
            encoded = encoded.chars().fold(String::new(), |mut text, ch| {
                if ch.is_control() {
                    text.push_str(&format!("\\u{:04x}", ch as u32));
                } else {
                    text.push(ch);
                }
                text
            });
        }
        writeln!(out, "{encoded}")?;
    } else {
        let cutoff = if response.truncated {
            " (truncated)"
        } else {
            ""
        };
        writeln!(
            out,
            "HTTP {} · {} ms · {} bytes{cutoff}",
            response.status,
            response.elapsed_ms,
            response.body.len()
        )?;
        if !response.body.is_empty() {
            let display = response.pretty_body();
            if terminal {
                writeln!(out, "{}", escape_controls(&display))?;
            } else {
                writeln!(out, "{display}")?;
            }
        }
    }
    out.flush()?;
    Ok(())
}

fn escape_controls(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for ch in text.chars() {
        if ch.is_control() && !matches!(ch, '\n' | '\t') {
            escaped.extend(ch.escape_default());
        } else {
            escaped.push(ch);
        }
    }
    escaped
}

fn broken_pipe(error: &anyhow::Error) -> bool {
    error
        .downcast_ref::<io::Error>()
        .is_some_and(|error| error.kind() == io::ErrorKind::BrokenPipe)
        || error
            .downcast_ref::<serde_json::Error>()
            .is_some_and(|error| error.io_error_kind() == Some(io::ErrorKind::BrokenPipe))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_output_escapes_controls_from_the_server() {
        let text = "\u{1b}[2J\u{9b}31m\u{7f}\tplain\n";
        let response = Response {
            status: 200,
            url: "http://127.0.0.1/".into(),
            headers: vec![Header {
                name: "x-fixture".into(),
                value: text.into(),
            }],
            body: text.into(),
            elapsed_ms: 1,
            truncated: false,
        };
        for json in [false, true] {
            let mut out = Vec::new();
            print_response(&mut out, &response, json, true).unwrap();
            let shown = String::from_utf8(out).unwrap();
            assert!(!shown.contains(|ch: char| ch.is_control() && !matches!(ch, '\n' | '\t')));
            if json {
                let envelope: serde_json::Value = serde_json::from_str(&shown).unwrap();
                assert_eq!(envelope["body"], text);
                assert_eq!(envelope["headers"][0]["value"], text);
            }
        }
    }
}
