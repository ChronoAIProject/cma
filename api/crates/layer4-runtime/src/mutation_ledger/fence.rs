use crate::failure::Result;

pub(super) fn encode(value: u64) -> [u8; 8] {
    value.to_be_bytes()
}

pub(super) fn decode(value: &[u8]) -> Result<u64> {
    let bytes: [u8; 8] = value.try_into().map_err(|_| super::invalid())?;
    let fence = u64::from_be_bytes(bytes);
    if fence == 0 {
        return Err(super::invalid());
    }
    Ok(fence)
}

use rusqlite::{Connection, OptionalExtension};
use serde::Serialize;

use super::{invalid, storage_error};
use crate::failure::RuntimeError;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Descendants {
    Preserve,
    Invalidate,
    ActivateOnSuccess,
}

impl Descendants {
    pub(super) fn value(self) -> i64 {
        match self {
            Self::Preserve => 0,
            Self::Invalidate => 1,
            Self::ActivateOnSuccess => 2,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum MutationScope {
    Sandbox,
    Workspace { workspace: String },
    AgentSlot { workspace: String, slot: String },
}

impl MutationScope {
    pub(super) fn key(&self) -> Result<String> {
        let valid =
            |id: &str| !id.is_empty() && id.len() <= 256 && !id.chars().any(char::is_control);
        match self {
            Self::Workspace { workspace } if !valid(workspace) => return Err(invalid()),
            Self::AgentSlot { workspace, slot } if !valid(workspace) || !valid(slot) => {
                return Err(invalid());
            }
            _ => {}
        }
        serde_json::to_string(self).map_err(|_| invalid())
    }

    pub(super) fn parent_barriers(&self, db: &Connection) -> Result<[i64; 2]> {
        let barrier = |parent: Self| -> Result<i64> {
            let state: Option<(i64, bool)> = db
                .query_row(
                    "SELECT barrier,blocked FROM mutation_scopes WHERE scope=?",
                    [parent.key()?],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()
                .map_err(|_| storage_error())?;
            match state {
                Some((_, true)) => Err(parent_superseded()),
                Some((barrier, false)) => Ok(barrier),
                None => Ok(0),
            }
        };
        match self {
            Self::Sandbox => Ok([0, 0]),
            Self::Workspace { .. } => Ok([barrier(Self::Sandbox)?, 0]),
            Self::AgentSlot { workspace, .. } => Ok([
                barrier(Self::Sandbox)?,
                barrier(Self::Workspace {
                    workspace: workspace.clone(),
                })?,
            ]),
        }
    }
}

pub(super) fn parent_superseded() -> RuntimeError {
    RuntimeError::rejected(
        "runtime_mutation_parent_superseded",
        "the parent resource no longer authorizes this mutation",
    )
}

#[derive(Clone, Debug)]
pub(crate) enum MutationLifetime {
    /// A filesystem effect on the exact retained home.
    Home,
    /// A boot-local effect. Supply the current supervisor's verified boot ID.
    Runtime { boot_id: String },
}

impl MutationLifetime {
    pub(super) fn binding(&self, generation: [u8; 8]) -> Result<([u8; 8], Option<&str>)> {
        match self {
            Self::Home => Ok(([0; 8], None)),
            Self::Runtime { boot_id }
                if boot_id.len() == 32
                    && boot_id
                        .bytes()
                        .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)) =>
            {
                Ok((generation, Some(boot_id)))
            }
            Self::Runtime { .. } => Err(invalid()),
        }
    }
}
