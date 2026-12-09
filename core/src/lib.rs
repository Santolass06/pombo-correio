#![cfg_attr(test, allow(clippy::disallowed_methods, reason = "os testes releem os ficheiros que eles próprios escreveram"))]

pub mod chunk;
pub mod crypto;
pub mod error;
pub mod family;
pub mod identity;
pub mod regular;
pub mod root;
pub mod xwing;

pub use error::{Error, Result};
