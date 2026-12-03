//! What the agent trusts before it runs the Copilot CLI: the program file (by hash) and the
//! directories on its path.

pub(crate) mod pins;

#[cfg(unix)]
mod unix;
#[cfg(unix)]
pub(crate) use unix::*;

#[cfg(not(unix))]
mod windows;
#[cfg(not(unix))]
pub(crate) use windows::*;
