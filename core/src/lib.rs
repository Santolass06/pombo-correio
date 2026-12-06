//! Pombo-Correio core: protocol, identity, encryption and content addressing.
//!
//! This crate knows nothing about the graphical interface or the relay. It is
//! shared by every target: desktop client, Android, the relay and, through
//! `wasm32`, the iOS PWA. Keeping this layer free of network I/O is what lets
//! the iPhone run exactly the same logic as Linux.

#![cfg_attr(test, allow(clippy::disallowed_methods, reason = "os testes releem os ficheiros que eles próprios escreveram"))]

pub mod chunk;
pub mod crypto;
pub mod error;
pub mod family;
pub mod identity;
pub mod regular;
pub mod root;

pub use error::{Error, Result};
