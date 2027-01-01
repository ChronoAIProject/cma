//! Decide what a reopened image update attaches and which credential it keeps.

use super::revive_publication::rules::{own_attachment_is_proved, AnsweredAgent, ReopenedAgent};
#[cfg(verus_keep_ghost)]
use super::revive_publication::rules::{own_attachment_rule, revived_agent_rule};
use crate::sandbox_custody_validation::{allows_retained_revive_credential, ReviveCredentialCheck};
#[cfg(verus_keep_ghost)]
use crate::sandbox_custody_validation::{
    retained_revive_credential_rule, revive_observations_ready,
};
use cma_sandbox_domain::lease::MajorOpKind;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("image_update_reopen_rules_spec.rs");

/// The operation that holds a paused Agent and the update that reopens it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ReopeningUpdate<'a> {
    pub held_kind: MajorOpKind,
    pub held_operation: &'a str,
    pub operation: &'a str,
    pub fence: u64,
}

/// Rule — A reopened Agent is still held by this update, and its receiver answered under the fence of this update. It is attached only with its whole proof.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures update_attachment_rule(update, agent, sandbox, answer, reopened, generation, admitted)))]
pub fn update_attachment_admitted(
    update: ReopeningUpdate<'_>,
    agent: (&str, &str),
    sandbox: (&str, &str),
    answer: AnsweredAgent<'_>,
    reopened: ReopenedAgent<'_>,
    generation: u64,
) -> bool {
    matches!(update.held_kind, MajorOpKind::UpdateSandboxImage)
        && update.held_operation == update.operation
        && answer.fence == update.fence
        && own_attachment_is_proved(agent, sandbox, answer, reopened, generation)
}

/// Rule — An update keeps the credential that is in custody. The reopened Sandbox names the same credential, and no other authority waits for it.
#[cfg_attr(verus_keep_ghost, verus_spec(kept =>
    requires reopened_credential_ready(stored, expected, custody, unchanged),
    ensures reopened_credential_rule(stored, expected, custody, unchanged, pending, kept)
))]
pub fn reopened_credential_kept<A>(
    stored: (&str, &str),
    expected: (&str, &str),
    custody: impl Fn(ReviveCredentialCheck) -> bool,
    unchanged: impl FnOnce() -> bool,
    pending: Option<A>,
) -> bool {
    allows_retained_revive_credential(stored, expected, custody) && unchanged() && pending.is_none()
}

/// Rule — Use the first Agent with this exact ID in the supplied order.
#[cfg_attr(verus_keep_ghost, verus_spec(position => ensures first_update_agent_rule(ids@, id, position)))]
pub fn first_update_agent(ids: &[&str], id: &str) -> Option<usize> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= ids.len(),
            forall |i: int| 0 <= i < index ==> (#[trigger] ids@[i])@ != id@,
        decreases ids.len() - index
    ))]
    while index < ids.len() {
        if ids[index] == id {
            return Some(index);
        }
        index += 1;
    }
    None
}
