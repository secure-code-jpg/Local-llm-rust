//! The only crate allowed to own native inference objects.
#![deny(unsafe_code)]
#[allow(unsafe_code)]
mod ffi;
mod memory;
pub use ffi::{Engine, Token};
