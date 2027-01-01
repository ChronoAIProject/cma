//! Explicit operator command. No server, scheduler or startup activation.
#[path = "retirement_archive/command_adapter.rs"]
mod command;
pub(crate) mod export;
#[path = "retirement_archive/readback_adapter.rs"]
pub(crate) mod verify;
pub(crate) use cma_core_store::retirement_archive::*;
pub(crate) use command::{command, is_command};
#[cfg(test)]
pub(crate) mod tests;
