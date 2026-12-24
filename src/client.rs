use std::borrow::Cow;
use std::io::{self, Read, Write};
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
            && let Ok(json) = serde_json::from_slice::<serde_json::Value>(&self.body)
            && let Some(pretty) = pretty_json(&json, MAX_PRETTY_BYTES)
        {
            return pretty;
        }
        self.body_text().into_owned()
    }
}

fn pretty_json(json: &serde_json::Value, max_bytes: usize) -> Option<String> {
    struct Bounded {
        text: Vec<u8>,
        max_bytes: usize,
    }
    impl Write for Bounded {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            if bytes.len() > self.max_bytes - self.text.len() {
                return Err(io::ErrorKind::FileTooLarge.into());
            }
            self.text.extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let mut output = Bounded {
        text: Vec::new(),
        max_bytes,
    };
    serde_json::to_writer_pretty(&mut output, json).ok()?;
    String::from_utf8(output.text).ok()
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
    if !request.query.is_empty() {
        let mut query = url.query_pairs_mut();
        for pair in &request.query {
            let name = environment.render(&pair.name, MAX_FIELD_BYTES)?;
            let value = environment.render(&pair.value, MAX_FIELD_BYTES)?;
            query.append_pair(&name, &value);
        }
    }

    let mut headers = HeaderMap::new();
    for pair in &request.headers {
        let name = HeaderName::from_bytes(pair.name.trim().as_bytes())
            .context("invalid HTTP header name")?;
        let expanded = environment.render(&pair.value, MAX_FIELD_BYTES)?;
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
    fn formatted_json_stops_at_the_size_limit() {
        let json = serde_json::json!([[[[1, 2, 3]]]]);
        let pretty = serde_json::to_string_pretty(&json).unwrap();
        assert_eq!(pretty_json(&json, pretty.len()), Some(pretty.clone()));
        assert_eq!(pretty_json(&json, pretty.len() - 1), None);
    }
}
