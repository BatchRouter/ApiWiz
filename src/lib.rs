//! ApiWiz request templates and bounded HTTP execution.

mod client;
mod model;

pub use client::{ClientOptions, MAX_REQUEST_BYTES, Response, execute, indent_json};
pub use model::{
    Auth, BodyFormat, Collection, Environment, Header, NamedRequest, Request, credential_field,
};
