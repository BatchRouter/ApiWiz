//! ApiWiz request templates and bounded HTTP execution.

mod cli;
mod client;
#[cfg(feature = "desktop")]
mod desktop;
mod model;

pub use cli::run_cli;
pub use client::{ClientOptions, MAX_REQUEST_BYTES, Response, execute, indent_json};
pub use model::{
    Auth, BodyFormat, Collection, Environment, Header, NamedRequest, Request, credential_field,
};
