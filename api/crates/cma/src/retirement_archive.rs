//! Explicit operator command. No server, scheduler or startup activation.
mod command;
pub(crate) mod export;
pub(crate) mod verify;
pub(crate) use cma_core_store::retirement_archive::*;
pub(crate) use command::{command, is_command};
#[cfg(test)]
pub(crate) mod tests;
