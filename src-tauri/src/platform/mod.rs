//! Native calls that differ per OS. macOS gets the real implementation; elsewhere Clippo falls
//! back to content polling and copy only, exactly like the Electron app on Linux.

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::*;

#[cfg(not(target_os = "macos"))]
mod other;
#[cfg(not(target_os = "macos"))]
pub use other::*;
