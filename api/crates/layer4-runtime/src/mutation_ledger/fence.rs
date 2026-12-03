use crate::failure::Result;
use layer3_adapter::wire::v4::MutationRefusal;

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

use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;

use super::{authority, invalid, storage_error, Fenced, Ledger, Mutation};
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

/// Each scope has its own fence sequence. Active credential delivery advances
/// with custody generations rather than major-operation fences, so
/// `Credential` is fenced apart from `Sandbox` while honoring its barrier.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum MutationScope {
    Sandbox,
    Workspace { workspace: String },
    AgentSlot { workspace: String, slot: String },
    Credential,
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
            Self::Workspace { .. } | Self::Credential => Ok([barrier(Self::Sandbox)?, 0]),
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

pub(super) fn check_fence(db: &Connection, scope: &str, accepted: u64) -> Fenced<u64> {
    let current: Option<Vec<u8>> = db
        .query_row(
            "SELECT current_fence FROM mutation_scopes WHERE scope=?",
            [scope],
            |row| row.get(0),
        )
        .optional()
        .map_err(|_| storage_error())?;
    let current = current.as_deref().map(decode).transpose()?.unwrap_or(0);
    if accepted < current {
        return Ok(Err(MutationRefusal::StaleFence {
            current_fence: current,
        }));
    }
    Ok(Ok(current))
}

impl Ledger {
    /// Read the applicable fence before consulting an external retirement archive.
    /// Admission rechecks it before accessing a receipt or claiming an effect.
    pub(crate) async fn check_mutation_fence(
        &self,
        authority_fence: u64,
        mutation: &Mutation,
    ) -> Fenced<()> {
        self.verify()?;
        let scope = mutation.scope.key()?;
        let mutation = mutation.clone();
        self.storage
            .call(move |db| {
                let tx = db.transaction().map_err(|_| storage_error())?;
                Ok(check_admission(&tx, &scope, authority_fence, &mutation)?.map(|_| ()))
            })
            .await
    }
}

pub(super) fn check_admission<'a>(
    db: &Connection,
    scope: &str,
    accepted: u64,
    mutation: &'a Mutation,
) -> Fenced<(u64, authority::Historical<'a>)> {
    if accepted == 0 {
        return Err(invalid());
    }
    let current = match check_fence(db, scope, accepted)? {
        Ok(current) => current,
        Err(refusal) => return Ok(Err(refusal)),
    };
    let historical = authority::historical(db, mutation)?;
    if accepted < historical.fence {
        return Ok(Err(MutationRefusal::StaleFence {
            current_fence: historical.fence,
        }));
    }
    Ok(Ok((current, historical)))
}

/// Opening or closing a Workspace subtree requires its latest admission.
/// A retained earlier operation cannot publish over a newer barrier change.
pub(super) fn verify_workspace_admission(
    db: &Connection,
    mutation: &Mutation,
    scope: &str,
    admission_rank: i64,
) -> Result<()> {
    if !matches!(mutation.scope, MutationScope::Workspace { .. })
        || mutation.descendants == Descendants::Preserve
    {
        return Ok(());
    }
    let owns_closure = db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM mutation_scopes WHERE scope=? AND admissions=?
         AND (?=0 OR (blocked=1 AND barrier>0)))",
            (
                scope,
                admission_rank,
                mutation.descendants == Descendants::Invalidate,
            ),
            |row| row.get::<_, bool>(0),
        )
        .map_err(|_| storage_error())?;
    if owns_closure {
        Ok(())
    } else {
        Err(parent_superseded())
    }
}

/// Bootstrap and batch restore reestablish runtime state on the currently
/// verified receiver. Their original request remains bound to the same Home.
pub(super) fn allow_receiver_reexecution(
    mutation: &Mutation,
    prior: (&[u8], Option<&str>),
    next: (&[u8], Option<&str>),
) -> bool {
    matches!(mutation.scope, MutationScope::Sandbox)
        && matches!(mutation.action, "bootstrap" | "restore_and_reopen_batch")
        && prior.1.is_some()
        && next.1.is_some()
        && next.1 != prior.1
        && next.0 >= prior.0
}

pub(super) fn rebind_receiver(
    db: &Connection,
    scope: &str,
    operation: &str,
    binding: (&[u8], Option<&str>),
    state: i64,
    require_reserve: impl FnOnce() -> Result<()>,
) -> Result<()> {
    if state == 4 {
        return Err(RuntimeError::rejected(
            "runtime_mutation_outcome_unknown",
            "resolve the earlier receiver's indeterminate effect before reexecution",
        ));
    }
    require_reserve()?;
    // A Started effect still needs reconciliation. Retained terminal receipts
    // were specific to the earlier receiver and cannot be replayed on this one.
    let state = i64::from(state == 1);
    db.execute(
        "UPDATE mutation_receipts SET generation=?,boot_id=?,state=?,terminal_rank=NULL,outcome=NULL
         WHERE scope=? AND operation=?",
        params![binding.0, binding.1, state, scope, operation],
    ).map_err(|_| storage_error())?;
    Ok(())
}
