//! Build the Paused Revive postimage after the retained publication decision.

use cma_sandbox_domain::{runtime_binding::RuntimeBinding, status::SandboxStatus};

use super::revive_rules::ReviveRollbackPublication;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("revive_paused_plan_spec.rs");

/// The actual request fields that decide whether the pinned image work failed.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ReviveFollowup<'a> {
    pub target: &'a str,
    pub requested_at: &'a str,
    pub started_at: Option<&'a str>,
    pub completed_at: Option<&'a str>,
    pub failed_at: Option<&'a str>,
}

/// The fields set on an unstarted follow-up for the admitted image.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReviveFollowupFailure<'a> {
    pub started_at: &'a str,
    pub failed_at: &'a str,
    pub class: &'static str,
    pub detail: &'static str,
}

/// The updates applied to one clone of the actual parent before model calls.
/// Absent source, Home generation or follow-up updates preserve those fields.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RevivePausedChanges<'a, Provision> {
    pub source: Option<RuntimeBinding>,
    pub home_generation: Option<u64>,
    pub provision: Option<Provision>,
    pub followup: Option<ReviveFollowupFailure<'a>>,
}

// Rule — Stage one exact Paused rollback postimage only after admission, then clear the pin, transition and validate in order; return the first refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires paused_revive_questions(
        &publication, &operation_source, home_generation, followup, at, stage, clear_pin, transition, validate,
    ),
    ensures prepare_revive_paused_plan_rule(
        &publication, &operation_source, home_generation, followup, at, conflict,
        stage, clear_pin, transition, validate, &result,
    ),
))]
pub fn prepare_revive_paused_plan<'a, Parent, Provision, Error>(
    publication: Option<ReviveRollbackPublication>,
    mut operation_source: RuntimeBinding,
    home_generation: Option<u64>,
    followup: (Option<&'a str>, Option<ReviveFollowup<'a>>),
    at: &'a str,
    conflict: Error,
    stage: impl FnOnce(RevivePausedChanges<'a, Provision>) -> Parent,
    clear_pin: impl FnOnce((Parent, Option<String>)) -> Result<Parent, Error>,
    transition: impl FnOnce((Parent, SandboxStatus, &'a str)) -> Result<Parent, Error>,
    validate: impl FnOnce(&Parent) -> Result<(), Error>,
) -> Result<Parent, Error> {
    #[cfg(verus_keep_ghost)]
    proof_decl! {
        let ghost original_publication = publication;
        let ghost original_source = operation_source;
        let ghost original_home = home_generation;
        let ghost original_followup = followup;
    }
    let Some(publication) = publication else {
        return Err(conflict);
    };
    let (source, home_generation) = match publication {
        ReviveRollbackPublication::KeepSource => (None, None),
        ReviveRollbackPublication::AdvanceSource(generation) => {
            operation_source.provision_generation = Some(generation);
            operation_source.boot_id = None;
            let home_generation = match home_generation {
                Some(_) => Some(generation),
                None => None,
            };
            (Some(operation_source), home_generation)
        }
    };
    let followup = match followup {
        (Some(pin), Some(request))
            if request.target == pin
                && request.started_at.is_none()
                && request.completed_at.is_none()
                && request.failed_at.is_none() =>
        {
            Some(ReviveFollowupFailure {
                started_at: request.requested_at,
                failed_at: at,
                class: "runtime_update_failed",
                detail: "the runtime revive before image update did not complete",
            })
        }
        _ => None,
    };
    let changes = RevivePausedChanges {
        source,
        home_generation,
        provision: None,
        followup,
    };
    #[cfg(verus_keep_ghost)]
    proof! {
        assert(original_publication matches Some(plan) && plan == publication);
        assert(paused_revive_changes(
            &publication, &original_source, original_home, original_followup, at, changes,
        ));
        assert(stage.requires((changes,)));
    }
    let parent = stage(changes);
    let parent = clear_pin((parent, None))?;
    let parent = transition((parent, SandboxStatus::Paused, at))?;
    validate(&parent)?;
    Ok(parent)
}
