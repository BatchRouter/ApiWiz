use std::borrow::Cow;
use std::io::Read;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use reqwest::blocking::Client;
use reqwest::header::{AUTHORIZATION, CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue};
use reqwest::{Method, Url, redirect};

use crate::{Auth, BodyFormat, Environment, Header, Request};

pub const MAX_REQUEST_BYTES: usize = 32 * 1024 * 1024;
/// Indentation can expand nested JSON to many times its captured size.
const MAX_PRETTY_BYTES: usize = 64 * 1024 * 1024;
const MAX_FIELD_BYTES: usize = 64 * 1024;
// Keep room for generated headers in both this map and the HTTP client's map.
const MAX_HEADERS: usize = 1024;
const MAX_TIMEOUT: Duration = Duration::from_secs(300);

#[derive(Clone, Copy, Debug)]
pub struct ClientOptions {
    pub timeout: Duration,
    pub max_body_bytes: usize,
}

impl Default for ClientOptions {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(30),
            max_body_bytes: 4 * 1024 * 1024,
        }
    }
}

#[derive(Clone)]
pub struct Response {
    pub status: u16,
    /// The request URL template as provided, without filling variables into it.
    pub url: String,
    pub headers: Vec<Header>,
    pub body: Vec<u8>,
    pub elapsed_ms: u64,
    pub truncated: bool,
}

impl Response {
    pub fn body_text(&self) -> Cow<'_, str> {
        String::from_utf8_lossy(&self.body)
    }

    pub fn pretty_body(&self) -> String {
        if !self.truncated
            && let Ok(json) = std::str::from_utf8(&self.body)
            && let Ok(Some(pretty)) = indent_json(json, MAX_PRETTY_BYTES)
        {
            return pretty;
        }
        self.body_text().into_owned()
    }
}

/// Indent JSON text without reading its values, so that numbers, escapes and the order of
/// keys stay as written. Returns `None` if the result would be longer than `max_bytes`.
pub fn indent_json(json: &str, max_bytes: usize) -> serde_json::Result<Option<String>> {
    fn new_line(text: &mut String, depth: usize) {
        text.push('\n');
        text.extend(std::iter::repeat_n("  ", depth));
    }
    serde_json::from_str::<serde::de::IgnoredAny>(json)?;
    let mut text = String::new();
    let (mut depth, mut quoted, mut escaped, mut opened) = (0_usize, false, false, false);
    for ch in json.chars() {
        if quoted {
            text.push(ch);
            quoted = escaped || ch != '"';
            escaped = !escaped && ch == '\\';
        } else if !ch.is_ascii_whitespace() {
            let closing = matches!(ch, '}' | ']');
            if closing {
                depth -= 1;
            }
            // A new line goes inside a filled object or array, not an empty one.
            if opened != closing {
                new_line(&mut text, depth);
            }
            opened = matches!(ch, '{' | '[');
            depth += usize::from(opened);
            quoted = ch == '"';
            text.push(ch);
            match ch {
                ',' => new_line(&mut text, depth),
                ':' => text.push(' '),
                _ => (),
            }
        }
        if text.len() > max_bytes {
            return Ok(None);
        }
    }
    Ok(Some(text))
}

pub fn execute(
    request: &Request,
    environment: &Environment,
    options: ClientOptions,
) -> Result<Response> {
    ensure!(
        (Duration::from_millis(1)..=MAX_TIMEOUT).contains(&options.timeout),
        "timeout must be between 1 ms and 300 seconds"
    );
    ensure!(
        (1..=MAX_REQUEST_BYTES).contains(&options.max_body_bytes),
        "response size limit must be between 1 and 33554432 bytes"
    );

    let method = Method::from_bytes(request.method.as_bytes()).context("invalid HTTP method")?;
    let expanded = environment.render(&request.url, MAX_FIELD_BYTES)?;
    let mut url = Url::parse(&expanded).context("invalid request URL")?;
    ensure!(
        matches!(url.scheme(), "http" | "https") && url.host().is_some(),
        "request URL must be an absolute HTTP or HTTPS URL"
    );
    ensure!(
        url.username().is_empty() && url.password().is_none(),
        "use request authentication instead of credentials in the URL"
    );
    url.set_fragment(None);
    // Bound the encoded result as well as each input. A short template can
    // repeat a large variable in many query pairs or headers.
    ensure!(
        url.as_str().len() <= MAX_FIELD_BYTES,
        "request URL exceeds 64 KiB"
    );
    for pair in &request.query {
        let name = environment.render(&pair.name, MAX_FIELD_BYTES)?;
        let value = environment.render(&pair.value, MAX_FIELD_BYTES)?;
        url.query_pairs_mut().append_pair(&name, &value);
        ensure!(
            url.as_str().len() <= MAX_FIELD_BYTES,
            "request URL exceeds 64 KiB"
        );
    }

    ensure!(
        request.headers.len() <= MAX_HEADERS,
        "request exceeds {MAX_HEADERS} headers"
    );
    let mut header_bytes = 0_usize;
    let mut headers = HeaderMap::new();
    for pair in &request.headers {
        let name = HeaderName::from_bytes(pair.name.trim().as_bytes())
            .context("invalid HTTP header name")?;
        let expanded = environment.render(&pair.value, MAX_FIELD_BYTES)?;
        header_bytes += name.as_str().len() + expanded.len();
        ensure!(
            header_bytes <= MAX_REQUEST_BYTES,
            "expanded headers exceed 32 MiB"
        );
        let mut value = HeaderValue::from_str(&expanded)
            .with_context(|| format!("invalid value for header {name}"))?;
        if name == AUTHORIZATION || name == "proxy-authorization" || name == "cookie" {
            value.set_sensitive(true);
        }
        headers.append(name, value);
    }
    ensure!(
        request.auth == Auth::None || !headers.contains_key(AUTHORIZATION),
        "use either an Authorization header or request authentication"
    );

    let body = request
        .body
        .as_deref()
        .map(|template| match request.body_format {
            BodyFormat::Text => environment.render(template, MAX_REQUEST_BYTES),
            BodyFormat::Json => environment.render_json(template, MAX_REQUEST_BYTES),
        })
        .transpose()?;
    if let Some(body) = &body
        && request.body_format == BodyFormat::Json
    {
        serde_json::from_str::<serde_json::Value>(body).context("invalid JSON request body")?;
        headers
            .entry(CONTENT_TYPE)
            .or_insert(HeaderValue::from_static("application/json"));
    }

    let client = Client::builder()
        .timeout(options.timeout)
        .redirect(redirect::Policy::none())
        .user_agent(concat!("ApiWiz/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(reqwest::Error::without_url)
        .context("could not initialize the HTTP client")?;
    let mut outgoing = client
        .request(method, url)
        .timeout(options.timeout)
        .headers(headers);
    outgoing = match &request.auth {
        Auth::None => outgoing,
        Auth::BearerEnv { token_var } => outgoing.bearer_auth(environment.resolve(token_var)?),
        Auth::BasicEnv {
            username_var,
            password_var,
        } => outgoing.basic_auth(
            environment.resolve(username_var)?,
            Some(environment.resolve(password_var)?),
        ),
    };
    if let Some(body) = body {
        outgoing = outgoing.body(body);
    }

    let started = Instant::now();
    let response = outgoing
        .send()
        .map_err(reqwest::Error::without_url)
        .context("HTTP request failed")?;
    let status = response.status().as_u16();
    let headers = response
        .headers()
        .iter()
        .map(|(name, value)| Header {
            name: name.as_str().to_owned(),
            value: String::from_utf8_lossy(value.as_bytes()).into_owned(),
        })
        .collect();
    let mut body = Vec::new();
    response
        .take(options.max_body_bytes as u64 + 1)
        .read_to_end(&mut body)
        .map_err(|error| {
            anyhow::anyhow!("could not read the HTTP response body ({})", error.kind())
        })?;
    let truncated = body.len() > options.max_body_bytes;
    body.truncate(options.max_body_bytes);
    Ok(Response {
        status,
        url: request.url.clone(),
        headers,
        body,
        elapsed_ms: started.elapsed().as_millis() as u64,
        truncated,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oversized_request_metadata_fails_before_sending() {
        let mut request = Request {
            url: "http://127.0.0.1:1/".into(),
            ..Request::default()
        };
        let mut env = Environment::default();
        env.variables
            .insert("VALUE".into(), "/".repeat(MAX_FIELD_BYTES / 4));
        let pair = Header {
            name: "x-test".into(),
            value: "{{VALUE}}".into(),
        };
        let error = |request: &Request| {
            execute(request, &env, ClientOptions::default())
                .err()
                .unwrap()
                .to_string()
        };

        request.query = vec![pair.clone(); 2];
        assert_eq!(error(&request), "request URL exceeds 64 KiB");
        request.query.clear();
        request.headers = vec![pair; MAX_HEADERS + 1];
        assert_eq!(error(&request), "request exceeds 1024 headers");
    }

    #[test]
    fn formatted_json_stops_at_the_size_limit() {
        let json = serde_json::json!([[[[1, 2, 3], {}, []]]]);
        let pretty = serde_json::to_string_pretty(&json).unwrap();
        let compact = json.to_string();
        assert_eq!(
            indent_json(&compact, pretty.len()).unwrap(),
            Some(pretty.clone())
        );
        assert_eq!(indent_json(&compact, pretty.len() - 1).unwrap(), None);
    }

    #[test]
    fn formatted_json_keeps_numbers_keys_and_escapes_as_written() {
        let json =
            r#" {"z":123456789012345678901234567890,"a":0.10000000000000000001,"z":"\"{,\\"} "#;
        assert_eq!(
            indent_json(json, 1024).unwrap().unwrap(),
            "{\n  \"z\": 123456789012345678901234567890,\n  \"a\": 0.10000000000000000001,\n  \"z\": \"\\\"{,\\\\\"\n}"
        );
        assert!(indent_json("{\"a\":1} x", 1024).is_err());
    }
}
