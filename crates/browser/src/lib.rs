//! Optional editing tools. The native HTML form also works without WebAssembly.
#![forbid(unsafe_code)]

#[cfg(target_arch = "wasm32")]
mod batch;
#[cfg(target_arch = "wasm32")]
mod editor;
#[cfg(target_arch = "wasm32")]
mod schedule;
