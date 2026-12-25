use std::ffi::OsStr;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Command, Output};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use apiwiz::{Auth, Collection, Environment, Header, NamedRequest, Request};
use serde_json::Value;

fn cli() -> Command {
    cli_at(env!("CARGO_BIN_EXE_awz"))
}

fn cli_at(executable: impl AsRef<OsStr>) -> Command {
    let mut command = Command::new(executable);
    for proxy in [
        "HTTP_PROXY",
        "HTTPS_PROXY",
        "ALL_PROXY",
        "http_proxy",
        "https_proxy",
        "all_proxy",
    ] {
        command.env_remove(proxy);
    }
    command
}

fn server(reply: &'static [u8]) -> (String, JoinHandle<(String, Vec<u8>)>) {
    server_with(move |mut stream| stream.write_all(reply).unwrap())
}

fn server_with(
    respond: impl FnOnce(TcpStream) + Send + 'static,
) -> (String, JoinHandle<(String, Vec<u8>)>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let worker = thread::spawn(move || {
        let started = Instant::now();
        let stream = loop {
            match listener.accept() {
                Ok((stream, _)) => break stream,
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    assert!(
                        started.elapsed() < Duration::from_secs(8),
                        "request was not received"
                    );
                    thread::sleep(Duration::from_millis(10));
                }
                Err(error) => panic!("accept: {error}"),
            }
        };
        stream.set_nonblocking(false).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(4)))
            .unwrap();
        let mut reader = BufReader::new(stream);
        let mut headers = String::new();
        loop {
            let mut line = String::new();
            assert_ne!(
                reader.read_line(&mut line).unwrap(),
                0,
                "unexpected connection close"
            );
            if line == "\r\n" {
                break;
            }
            headers.push_str(&line);
        }
        let size = headers
            .lines()
            .filter_map(|line| line.split_once(':'))
            .find_map(|(name, value)| {
                name.eq_ignore_ascii_case("content-length")
                    .then(|| value.trim().parse::<usize>().unwrap())
            })
            .unwrap_or(0);
        let mut body = vec![0; size];
        reader.read_exact(&mut body).unwrap();
        respond(reader.into_inner());
        (headers, body)
    });
    (endpoint, worker)
}

fn result(output: Output) -> Value {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.stderr.is_empty());
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn sends_method_query_headers_json_and_environment_auth() {
    let (endpoint, worker) = server(b"HTTP/1.1 422 Unprocessable Content\r\nContent-Type: application/json\r\nX-Trace: first\r\nX-Trace: second\r\nContent-Length: 15\r\n\r\n{\"valid\":false}");
    let output = cli()
        .args([
            "PATCH",
            &format!("{endpoint}/items?keep=yes"),
            "--query",
            "label=café space",
            "--header",
            "X-Client: ApiWiz",
            "--json-body",
            r#"{"test":"{{APIWIZ_TEST_TEXT}}","count":{{APIWIZ_TEST_COUNT}}}"#,
            "--bearer-env",
            "APIWIZ_TEST_TOKEN",
            "--allow-env",
            "APIWIZ_TEST_TEXT",
            "--allow-env",
            "APIWIZ_TEST_COUNT",
            "--json",
        ])
        .env("APIWIZ_TEST_TOKEN", "local-fixture-token")
        .env("APIWIZ_TEST_TEXT", "quoted \"fixture\" \\")
        .env("APIWIZ_TEST_COUNT", "2")
        .output()
        .unwrap();
    let response = result(output);
    assert_eq!(response["status"], 422);
    assert_eq!(response["body"], r#"{"valid":false}"#);
    assert_eq!(response["body_bytes"], 15);
    assert_eq!(response["truncated"], false);
    assert_eq!(
        response["headers"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|header| header["name"] == "x-trace")
            .count(),
        2
    );

    let (headers, body) = worker.join().unwrap();
    assert!(
        headers.starts_with("PATCH /items?keep=yes&label=caf%C3%A9+space HTTP/1.1\r\n"),
        "{headers}"
    );
    let headers = headers.to_ascii_lowercase();
    assert!(headers.contains("x-client: apiwiz\r\n"));
    assert!(headers.contains("content-type: application/json\r\n"));
    assert!(headers.contains("authorization: bearer local-fixture-token\r\n"));
    assert_eq!(
        serde_json::from_slice::<Value>(&body).unwrap(),
        serde_json::json!({"test": "quoted \"fixture\" \\", "count": 2})
    );
}

#[test]
fn runs_saved_template_with_session_variables_and_basic_auth() {
    let (endpoint, worker) = server(b"HTTP/1.1 200 OK\r\nContent-Length: 11\r\n\r\n{\"ok\":true}");
    let temp = tempfile::tempdir().unwrap();
    let collection_path = temp.path().join("local collection.json");
    let environment_path = temp.path().join("local environment.json");
    let request = Request {
        method: "POST".into(),
        url: "{{BASE_URL}}/things/{{ITEM}}".into(),
        body: Some("tag={{ITEM}}".into()),
        auth: Auth::BasicEnv {
            username_var: "NAME".into(),
            password_var: "PASSWORD".into(),
        },
        ..Request::default()
    };
    Collection {
        requests: vec![NamedRequest {
            name: "upload sample".into(),
            request,
        }],
    }
    .save(&collection_path)
    .unwrap();
    let exported = std::fs::read_to_string(&collection_path).unwrap();
    assert!(exported.contains("{{BASE_URL}}"));
    assert!(!exported.contains(&endpoint));
    std::fs::write(&environment_path, serde_json::json!({"variables": {
        "BASE_URL": endpoint, "ITEM": "sample", "NAME": "local-user", "PASSWORD": "local-password"
    }}).to_string()).unwrap();

    let output = cli()
        .arg("run")
        .arg(&collection_path)
        .arg("upload sample")
        .arg("--env")
        .arg(&environment_path)
        .arg("--json")
        .output()
        .unwrap();
    let response = result(output);
    assert_eq!(response["url"], "{{BASE_URL}}/things/{{ITEM}}");
    assert_eq!(response["status"], 200);
    let (headers, body) = worker.join().unwrap();
    assert!(headers.starts_with("POST /things/sample HTTP/1.1\r\n"));
    assert!(
        headers
            .lines()
            .any(|line| line == "authorization: Basic bG9jYWwtdXNlcjpsb2NhbC1wYXNzd29yZA==")
    );
    assert_eq!(body, b"tag=sample");
}

#[test]
fn bounds_binary_response_and_does_not_follow_redirects() {
    let (endpoint, worker) = server(b"HTTP/1.1 302 Found\r\nLocation: /different-resource\r\nContent-Length: 6\r\n\r\n\xffabcde");
    let response = result(
        cli()
            .args(["GET", &endpoint, "--max-body-bytes", "3", "--json"])
            .output()
            .unwrap(),
    );
    assert_eq!(response["status"], 302);
    assert_eq!(response["body_bytes"], 3);
    assert_eq!(response["body_base64"], "/2Fi");
    assert_eq!(response["truncated"], true);
    worker.join().unwrap();
}

#[test]
fn a_collection_cannot_read_process_variables_without_explicit_allowlist() {
    let (endpoint, worker) = server(b"HTTP/1.1 204 No Content\r\nContent-Length: 0\r\n\r\n");
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("fixture.json");
    Collection {
        requests: vec![NamedRequest {
            name: "example".into(),
            request: Request {
                url: endpoint,
                headers: vec![Header {
                    name: "X-Fixture-Profile".into(),
                    value: "{{APIWIZ_FIXTURE_SECRET}}".into(),
                }],
                auth: Auth::BearerEnv {
                    token_var: "APIWIZ_FIXTURE_SECRET".into(),
                },
                ..Request::default()
            },
        }],
    }
    .save(&path)
    .unwrap();
    let command = || {
        let mut command = cli();
        command
            .arg("run")
            .arg(&path)
            .args(["example", "--json"])
            .env("APIWIZ_FIXTURE_SECRET", "synthetic-process-value");
        command
    };
    let denied = command().output().unwrap();
    assert_eq!(denied.status.code(), Some(1));
    assert!(denied.stdout.is_empty());
    let diagnostic = String::from_utf8_lossy(&denied.stderr);
    assert!(diagnostic.contains("APIWIZ_FIXTURE_SECRET"));
    assert!(!diagnostic.contains("synthetic-process-value"));

    let allowed = result(
        command()
            .args(["--allow-env", "APIWIZ_FIXTURE_SECRET"])
            .output()
            .unwrap(),
    );
    assert_eq!(allowed["status"], 204);
    let (headers, _) = worker.join().unwrap();
    assert!(
        headers
            .lines()
            .any(|line| line == "authorization: Bearer synthetic-process-value")
    );
    assert!(
        headers
            .lines()
            .any(|line| line == "x-fixture-profile: synthetic-process-value")
    );
}

#[test]
fn collection_errors_escape_control_characters() {
    let temp = tempfile::tempdir().unwrap();
    // Windows allows no such characters in a file name.
    let name = if cfg!(unix) {
        "collection\u{1b}]0;title\u{7}.json"
    } else {
        "collection.json"
    };
    let collection = temp.path().join(name);
    std::fs::write(
        &collection,
        r#"{"requests":[{"name":"example","request":{"auth":{"type":"\u001b]0;title\u0007\n\tawz: sent"}}}]}"#,
    )
    .unwrap();
    let output = cli()
        .arg("run")
        .arg(&collection)
        .arg("example")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    let diagnostic = String::from_utf8(output.stderr).unwrap();
    assert!(diagnostic.contains("invalid collection JSON"));
    assert!(!diagnostic.trim_end().contains(char::is_control));
}

#[test]
fn environment_file_errors_hide_values() {
    let temp = tempfile::tempdir().unwrap();
    let collection = temp.path().join("collection.json");
    let environment = temp.path().join("environment.json");
    std::fs::write(
        &collection,
        r#"{"requests":[{"name":"example","request":{"url":"http://127.0.0.1:9"}}]}"#,
    )
    .unwrap();
    for (contents, value) in [
        (r#"{"variables":{"PIN":12345678}}"#, "12345678"),
        (r#"{"variables":"synthetic-value"}"#, "synthetic-value"),
    ] {
        std::fs::write(&environment, contents).unwrap();
        let output = cli()
            .arg("run")
            .arg(&collection)
            .args(["example", "--env"])
            .arg(&environment)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1));
        let diagnostic = String::from_utf8(output.stderr).unwrap();
        assert!(diagnostic.contains("environment.json at line 1"));
        assert!(!diagnostic.contains(value), "{diagnostic}");
    }
}

#[cfg(unix)]
#[test]
fn a_process_variable_without_utf8_is_not_shown() {
    use std::os::unix::ffi::OsStrExt;

    let output = cli()
        .args([
            "GET",
            "http://127.0.0.1:9",
            "--bearer-env",
            "APIWIZ_FIXTURE",
        ])
        .env("APIWIZ_FIXTURE", OsStr::from_bytes(b"synthetic\xff"))
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    let diagnostic = String::from_utf8(output.stderr).unwrap();
    assert!(diagnostic.contains("APIWIZ_FIXTURE is not valid UTF-8"));
    assert!(!diagnostic.contains("synthetic"));
}

#[test]
fn a_missing_process_variable_is_reported_as_not_set() {
    let output = cli()
        .args(["GET", "http://127.0.0.1:9", "--bearer-env", "APIWIZ_UNSET"])
        .env_remove("APIWIZ_UNSET")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    let diagnostic = String::from_utf8(output.stderr).unwrap();
    assert!(diagnostic.contains("process variable APIWIZ_UNSET is not set"));
}

#[test]
fn total_deadline_covers_a_trickling_response_body() {
    let (endpoint, worker) = server_with(|mut stream| {
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 12\r\n\r\npartial")
            .unwrap();
        for bytes in [b"x".as_slice(), b"y", b"zzz"] {
            thread::sleep(Duration::from_millis(425));
            let _ = stream.write_all(bytes);
        }
    });
    let output = cli()
        .args(["GET", &endpoint, "--timeout", "1", "--json"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    assert!(String::from_utf8_lossy(&output.stderr).contains("response body"));
    worker.join().unwrap();
}

#[test]
fn rejects_an_untrusted_local_tls_certificate() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("https://{}", listener.local_addr().unwrap());
    let rcgen::CertifiedKey { cert, signing_key } =
        rcgen::generate_simple_self_signed(vec!["127.0.0.1".to_owned()]).unwrap();
    let key = rustls::pki_types::PrivatePkcs8KeyDer::from(signing_key.serialize_der());
    // Match the HTTP client's Ring backend in this synthetic TLS fixture.
    #[allow(deprecated)]
    let provider = rustls::crypto::ring::default_provider();
    let config = rustls::ServerConfig::builder_with_provider(Arc::new(provider))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![cert.der().clone()], key.into())
        .unwrap();
    let server = thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let connection = rustls::ServerConnection::new(Arc::new(config)).unwrap();
        let mut tls = rustls::StreamOwned::new(connection, stream);
        assert!(tls.read(&mut [0]).is_err());
    });
    let output = cli()
        .args(["GET", &endpoint, "--timeout", "3", "--json"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    assert!(
        String::from_utf8_lossy(&output.stderr)
            .to_ascii_lowercase()
            .contains("certificate"),
        "{output:?}"
    );
    server.join().unwrap();
}

#[test]
fn collection_save_refuses_literals_without_replacing_a_previous_file() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("collection.json");
    let mut item = NamedRequest {
        name: "request".into(),
        request: Request {
            url: "{{BASE_URL}}/items".into(),
            ..Request::default()
        },
    };
    Collection {
        requests: vec![item.clone()],
    }
    .save(&path)
    .unwrap();
    let before = std::fs::read(&path).unwrap();
    item.request.headers.push(Header {
        name: "X-Api-Key".into(),
        value: "dummy-literal".into(),
    });
    assert!(
        Collection {
            requests: vec![item.clone()]
        }
        .save(&path)
        .is_err()
    );
    assert_eq!(std::fs::read(&path).unwrap(), before);
    item.request.headers[0].value = "{{APIWIZ_TOKEN}}".into();
    item.request.url = "{{BASE_URL}}/items?access_token=dummy-literal".into();
    assert!(
        Collection {
            requests: vec![item.clone()]
        }
        .save(&path)
        .is_err()
    );
    assert_eq!(std::fs::read(&path).unwrap(), before);
    item.request.url = "{{BASE_URL}}/items?access_token={{APIWIZ_TOKEN}}".into();
    Collection {
        requests: vec![item],
    }
    .save(&path)
    .unwrap();
    assert!(
        !std::fs::read_to_string(path)
            .unwrap()
            .contains("dummy-literal")
    );
}

#[test]
fn collection_save_recognizes_provider_credential_names() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("collection.json");
    let save = |name: &str, value: &str| {
        Collection {
            requests: vec![NamedRequest {
                name: "request".into(),
                request: Request {
                    url: "{{BASE_URL}}/items".into(),
                    headers: vec![Header {
                        name: name.into(),
                        value: value.into(),
                    }],
                    ..Request::default()
                },
            }],
        }
        .save(&path)
    };
    for name in [
        "PRIVATE-TOKEN",
        "X-Vault-Token",
        "X-Amz-Security-Token",
        "X-Auth-Key",
        "apikey",
        "X-Apikey",
        "X-Api-Token",
        "X-Gitlab-Token",
        "X-Access-Key",
        "X-Secret-Key",
        "X-Password",
        "X-Client-Secret",
        "accessToken",
        "clientSecret",
        "X-Statuspage-Token",
    ] {
        assert!(save(name, "dummy-literal").is_err(), "{name}");
        save(name, "{{APIWIZ_TOKEN}}").unwrap();
    }
    save("Idempotency-Key", "example-1").unwrap();
    for name in ["X-Page-Token", "next_page_token", "Continuation-Token"] {
        save(name, "place-in-a-list").unwrap();
    }
    save("include_secret", "true").unwrap();
}

#[test]
fn collection_save_accepts_placeholders_and_no_secret_next_to_them() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("collection.json");
    let save = |name: &str, value: &str| {
        let item = NamedRequest {
            name: "request".into(),
            request: Request {
                url: "{{BASE_URL}}/items".into(),
                headers: vec![Header {
                    name: name.into(),
                    value: value.into(),
                }],
                ..Request::default()
            },
        };
        Collection {
            requests: vec![item],
        }
        .save(&path)
    };
    for value in ["token {{T}}", "Token {{T}}", "bearer {{T}}", "ApiKey {{T}}"] {
        save("Authorization", value).unwrap();
    }
    save("Cookie", "session={{SID}}").unwrap();
    save("Cookie", "a={{A}}; b={{B}};").unwrap();
    for (name, value) in [
        ("Authorization", "token abc123"),
        ("Authorization", "abc123 {{T}}"),
        ("Authorization", "c2VjcmV0= {{T}}"),
        ("Authorization", "c2VjcmV0={{T}}"),
        ("Authorization", "{{A}} abc123 {{B}}"),
        ("Cookie", "session=abc; x={{Y}}"),
        ("Cookie", "x={{Y}}; abc123"),
        ("Cookie", "x={{Y}}abc123"),
        ("Cookie", ";"),
    ] {
        assert!(save(name, value).is_err(), "{name}: {value}");
    }
}

#[test]
fn collection_errors_do_not_quote_the_file() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("collection.json");
    std::fs::write(&path, r#"{"requests": "dummy-literal"}"#).unwrap();
    let error = format!("{:#}", Collection::load(&path).err().unwrap());
    assert!(error.contains("line 1"), "{error}");
    assert!(!error.contains("dummy-literal"), "{error}");
}

#[test]
fn a_byte_order_mark_is_accepted_and_a_flat_environment_is_not() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("file.json");
    std::fs::write(&path, "\u{feff}{\"variables\":{\"A\":\"b\"}}").unwrap();
    assert_eq!(Environment::load(&path).unwrap().variables["A"], "b");
    std::fs::write(&path, "\u{feff}{\"requests\":[]}").unwrap();
    assert!(Collection::load(&path).unwrap().requests.is_empty());
    std::fs::write(&path, r#"{"TOKEN":"synthetic-value"}"#).unwrap();
    let error = Environment::load(&path).err().unwrap().to_string();
    assert!(error.contains("\"variables\"") && !error.contains("synthetic-value"));
}

#[cfg(unix)]
#[test]
fn collection_save_keeps_a_link_and_the_file_permissions() {
    use std::os::unix::fs::{PermissionsExt, symlink};

    let temp = tempfile::tempdir().unwrap();
    let (file, link) = (temp.path().join("real.json"), temp.path().join("link.json"));
    std::fs::write(&file, r#"{"requests":[]}"#).unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
    symlink("real.json", &link).unwrap();
    let item = NamedRequest {
        name: "saved".into(),
        request: Request::default(),
    };
    Collection {
        requests: vec![item],
    }
    .save(&link)
    .unwrap();
    assert!(link.is_symlink());
    assert_eq!(Collection::load(&file).unwrap().requests.len(), 1);
    let mode = std::fs::metadata(&file).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o644);
}

#[test]
fn help_version_and_errors_keep_the_cli_automation_contract() {
    let version = cli().arg("--version").output().unwrap();
    assert_eq!(
        String::from_utf8_lossy(&version.stdout).trim(),
        concat!("awz ", env!("CARGO_PKG_VERSION"))
    );
    let help = cli().arg("--help").output().unwrap();
    assert!(help.status.success());
    let usage = "Usage: awz";
    let desktop_usage = format!("{usage}{} desktop", std::env::consts::EXE_SUFFIX);
    assert!(String::from_utf8_lossy(&help.stdout).contains(usage));
    for subcommand in ["desktop", "gui"] {
        let help = cli().args([subcommand, "--help"]).output().unwrap();
        assert!(help.status.success());
        assert!(String::from_utf8_lossy(&help.stdout).contains(&desktop_usage));
    }
    #[cfg(not(feature = "desktop"))]
    {
        let help = cli().output().unwrap();
        assert!(help.status.success());
        assert!(String::from_utf8_lossy(&help.stdout).contains(usage));
        let desktop = cli().arg("desktop").output().unwrap();
        assert_eq!(desktop.status.code(), Some(1));
        assert!(
            String::from_utf8_lossy(&desktop.stderr)
                .contains("does not include the desktop client")
        );
    }
    let malformed = cli()
        .args(["GET", "http://127.0.0.1:9", "--header", "invalid-header"])
        .output()
        .unwrap();
    assert_eq!(malformed.status.code(), Some(2));
    assert!(malformed.stdout.is_empty());

    let invalid = cli()
        .args(["GET", "file:///not-an-http-url", "--json"])
        .output()
        .unwrap();
    assert_eq!(invalid.status.code(), Some(1));
    assert!(invalid.stdout.is_empty());
    assert!(String::from_utf8_lossy(&invalid.stderr).contains("HTTP or HTTPS"));

    let absent = cli()
        .args(["GET", "{{APIWIZ_TEST_MISSING}}/status"])
        .env_remove("APIWIZ_TEST_MISSING")
        .output()
        .unwrap();
    assert_eq!(absent.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&absent.stderr)
            .contains("variable APIWIZ_TEST_MISSING has no value")
    );

    // The portable packages run the same program under its previous filename.
    let temp = tempfile::tempdir().unwrap();
    let alias = temp
        .path()
        .join(format!("apiwiz{}", std::env::consts::EXE_SUFFIX));
    std::fs::copy(env!("CARGO_BIN_EXE_awz"), &alias).unwrap();
    let version = cli_at(&alias).arg("--version").output().unwrap();
    assert!(version.status.success());
    assert_eq!(
        String::from_utf8_lossy(&version.stdout).trim(),
        concat!("apiwiz ", env!("CARGO_PKG_VERSION"))
    );
    let (endpoint, worker) = server(b"HTTP/1.1 204 No Content\r\nContent-Length: 0\r\n\r\n");
    let response = result(
        cli_at(&alias)
            .args(["GET", &endpoint, "--json"])
            .output()
            .unwrap(),
    );
    assert_eq!(response["status"], 204);
    worker.join().unwrap();
}
