use std::collections::{BTreeMap, BTreeSet};
use std::env::VarError;
use std::fs::File;
use std::io::{BufWriter, Read, Write};
use std::path::Path;

use anyhow::{Context, Result, anyhow, bail, ensure};
use reqwest::Url;
use serde::{Deserialize, Serialize};

const MAX_PROJECT_BYTES: usize = 8 * 1024 * 1024;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Header {
    pub name: String,
    pub value: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BodyFormat {
    #[default]
    Text,
    Json,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Auth {
    #[default]
    None,
    BearerEnv {
        token_var: String,
    },
    BasicEnv {
        username_var: String,
        password_var: String,
    },
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Request {
    pub method: String,
    pub url: String,
    pub query: Vec<Header>,
    pub headers: Vec<Header>,
    pub body: Option<String>,
    pub body_format: BodyFormat,
    pub auth: Auth,
}

impl Default for Request {
    fn default() -> Self {
        Self {
            method: "GET".into(),
            url: String::new(),
            query: Vec::new(),
            headers: Vec::new(),
            body: None,
            body_format: BodyFormat::Text,
            auth: Auth::None,
        }
    }
}

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Environment {
    pub variables: BTreeMap<String, String>,
}

impl Environment {
    pub fn load(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        // JSON type errors quote the unexpected value, which can be a credential here.
        serde_json::from_slice(&read_project(path)?).map_err(|error| {
            anyhow!(
                "invalid environment JSON in {} at line {} column {}. Use text values under \"variables\"",
                path.display(),
                error.line(),
                error.column()
            )
        })
    }

    /// Import one explicitly selected variable. Project templates only read this map.
    pub fn import_process_variable(&mut self, name: &str) -> Result<()> {
        ensure!(valid_name(name), "expected a variable name");
        if !self.variables.contains_key(name) {
            // A VarError for text that isn't UTF-8 would include the value.
            let value = std::env::var(name).map_err(|error| match error {
                VarError::NotPresent => anyhow!("process variable {name} is not set"),
                VarError::NotUnicode(_) => anyhow!("process variable {name} is not valid UTF-8"),
            })?;
            self.variables.insert(name.to_owned(), value);
        }
        Ok(())
    }

    pub(crate) fn resolve(&self, name: &str) -> Result<String> {
        ensure!(valid_name(name), "expected a variable name");
        self.variables
            .get(name)
            .cloned()
            .with_context(|| format!("variable {name} has no value"))
    }

    pub(crate) fn render(&self, template: &str, max_bytes: usize) -> Result<String> {
        self.render_variables(template, max_bytes, false)
    }

    pub(crate) fn render_json(&self, template: &str, max_bytes: usize) -> Result<String> {
        self.render_variables(template, max_bytes, true)
    }

    fn render_variables(&self, template: &str, max_bytes: usize, json: bool) -> Result<String> {
        let mut output = String::new();
        let mut rest = template;
        let mut quoted = false;
        while let Some((before, after)) = rest.split_once("{{") {
            let (placeholder, next) = after
                .split_once("}}")
                .context("unclosed variable placeholder")?;
            let value = self.resolve(placeholder.trim())?;
            if json {
                let mut escaped = false;
                for byte in before.bytes() {
                    match (quoted, escaped, byte) {
                        (_, true, _) => escaped = false,
                        (true, false, b'\\') => escaped = true,
                        (_, false, b'"') => quoted = !quoted,
                        _ => (),
                    }
                }
                ensure!(
                    !escaped,
                    "a JSON variable placeholder cannot begin inside an escape"
                );
            }
            let escaped_value;
            let value = if quoted {
                escaped_value = serde_json::to_string(&value)?;
                &escaped_value[1..escaped_value.len() - 1]
            } else {
                &value
            };
            ensure!(
                output
                    .len()
                    .saturating_add(before.len())
                    .saturating_add(value.len())
                    <= max_bytes,
                "expanded request field exceeds the supported size"
            );
            output.push_str(before);
            output.push_str(value);
            rest = next;
        }
        ensure!(
            output.len().saturating_add(rest.len()) <= max_bytes,
            "expanded request field exceeds the supported size"
        );
        output.push_str(rest);
        Ok(output)
    }
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.'))
}

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NamedRequest {
    pub name: String,
    pub request: Request,
}

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Collection {
    pub requests: Vec<NamedRequest>,
}

impl Collection {
    pub fn load(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        // JSON type errors quote the unexpected value, which can be a credential here.
        let collection: Self = serde_json::from_slice(&read_project(path)?).map_err(|error| {
            anyhow!(
                "invalid collection JSON in {} at line {} column {}. Use a list under \"requests\"",
                path.display(),
                error.line(),
                error.column()
            )
        })?;
        collection.validate_names()?;
        Ok(collection)
    }

    pub fn save(&self, path: impl AsRef<Path>) -> Result<()> {
        self.validate_names()?;
        for item in &self.requests {
            validate_template(&item.request).with_context(|| format!("request {:?}", item.name))?;
        }
        let path = path.as_ref();
        // Replace the file a link points to, and keep the link.
        let target = path.canonicalize().unwrap_or_else(|_| path.to_owned());
        let parent = target
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let mut staged = tempfile::NamedTempFile::new_in(parent)
            .context("could not stage the collection file")?;
        {
            let mut writer = BufWriter::new(staged.as_file_mut());
            serde_json::to_writer_pretty(&mut writer, self)
                .context("could not serialize the collection")?;
            writeln!(writer)?;
            writer.flush()?;
        }
        #[cfg(unix)]
        if let Ok(existing) = std::fs::metadata(&target) {
            staged
                .as_file()
                .set_permissions(existing.permissions())
                .context("could not keep the permissions of the collection file")?;
        }
        ensure!(
            staged.as_file().metadata()?.len() <= MAX_PROJECT_BYTES as u64,
            "collection exceeds the supported size"
        );
        // Without this a power cut can leave an empty file in place of the old one.
        staged
            .as_file()
            .sync_all()
            .with_context(|| format!("could not save {}", path.display()))?;
        staged
            .persist(&target)
            .map_err(|error| error.error)
            .with_context(|| format!("could not save {}", path.display()))?;
        Ok(())
    }

    fn validate_names(&self) -> Result<()> {
        let mut names = BTreeSet::new();
        for item in &self.requests {
            ensure!(
                !item.name.trim().is_empty(),
                "collection request names must not be empty"
            );
            ensure!(
                names.insert(&item.name),
                "duplicate collection request name {:?}",
                item.name
            );
        }
        Ok(())
    }
}

fn read_project(path: &Path) -> Result<Vec<u8>> {
    let file = File::open(path).with_context(|| format!("could not open {}", path.display()))?;
    let mut bytes = Vec::new();
    file.take(MAX_PROJECT_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .with_context(|| format!("could not read {}", path.display()))?;
    ensure!(
        bytes.len() <= MAX_PROJECT_BYTES,
        "{} exceeds the supported file size",
        path.display()
    );
    // Some Windows editors start UTF-8 files with a byte order mark.
    if bytes.starts_with(b"\xEF\xBB\xBF") {
        bytes.drain(..3);
    }
    Ok(bytes)
}

fn validate_template(request: &Request) -> Result<()> {
    for pair in request.headers.iter().chain(&request.query) {
        let cookie = ["cookie", "set-cookie"].iter().any(|name| {
            pair.name
                .trim()
                .replace('_', "-")
                .eq_ignore_ascii_case(name)
        });
        if credential_field(&pair.name)
            && !reference_value(&pair.value)
            && !(cookie && cookie_references(&pair.value))
        {
            bail!(
                "replace the literal credential in {:?} with a variable placeholder before saving",
                pair.name
            );
        }
    }
    // Treat a template such as {{BASE_URL}}/v1 as a relative path when checking its query.
    let parsed = Url::parse(&request.url)
        .or_else(|_| Url::parse(&format!("https://template.invalid/{}", request.url)));
    if let Ok(url) = parsed {
        ensure!(
            url.username().is_empty() && url.password().is_none(),
            "remove URL credentials and use an Auth variable before saving"
        );
        for (name, value) in url.query_pairs() {
            if credential_field(&name) && !reference_value(&value) {
                bail!(
                    "replace the literal credential in query parameter {name:?} with a variable placeholder before saving"
                );
            }
        }
    }
    // URL syntax can be incomplete while editing a template; userinfo in an authority still
    // needs to be removed before the template is exported.
    if let Some((_, address)) = request.url.split_once("://") {
        let authority = address.split(['/', '?', '#']).next().unwrap_or_default();
        ensure!(
            !authority.contains('@'),
            "remove URL credentials and use an Auth variable before saving"
        );
    }
    Ok(())
}

/// A placeholder, alone or after an authentication scheme, so no secret is in the text.
/// Neither is one in a switch such as `include_secret=true`.
fn reference_value(value: &str) -> bool {
    let value = value.trim();
    if matches!(value, "true" | "false") {
        return true;
    }
    let secret = match value.split_once(' ') {
        Some((scheme, rest))
            if ["bearer", "basic", "token", "apikey"]
                .iter()
                .any(|known| scheme.eq_ignore_ascii_case(known)) =>
        {
            rest
        }
        _ => value,
    };
    placeholder(secret)
}

/// Cookies such as `session={{SID}}; csrf={{CSRF}}`, with a placeholder for every value.
fn cookie_references(value: &str) -> bool {
    let mut pairs = value
        .split(';')
        .map(str::trim)
        .filter(|pair| !pair.is_empty())
        .peekable();
    pairs.peek().is_some()
        && pairs.all(|pair| {
            pair.split_once('=')
                .is_some_and(|(name, value)| valid_name(name.trim()) && placeholder(value))
        })
}

fn placeholder(text: &str) -> bool {
    text.trim()
        .strip_prefix("{{")
        .and_then(|text| text.strip_suffix("}}"))
        .is_some_and(|name| valid_name(name.trim()))
}

/// Whether a header or query parameter of this name normally holds a credential.
pub fn credential_field(name: &str) -> bool {
    let name = name.trim().to_ascii_lowercase().replace('_', "-");
    let ends_with_words = |words: &str| {
        name.strip_suffix(words)
            .is_some_and(|prefix| prefix.is_empty() || prefix.ends_with('-'))
    };
    // These name a place in a list of results.
    if ["page-token", "next-token", "continuation-token"]
        .into_iter()
        .any(ends_with_words)
    {
        return false;
    }
    matches!(
        name.as_str(),
        "authorization"
            | "proxy-authorization"
            | "cookie"
            | "set-cookie"
            | "key"
            | "token"
            | "password"
            | "secret"
    ) || [
        "apikey",
        "accesstoken",
        "authtoken",
        "idtoken",
        "refreshtoken",
        "clientsecret",
        "passwd",
        "-token",
        "-password",
        "-secret",
    ]
    .iter()
    .any(|suffix| name.ends_with(suffix))
        || ["api-key", "auth-key", "access-key", "secret-key"]
            .into_iter()
            .any(ends_with_words)
}
