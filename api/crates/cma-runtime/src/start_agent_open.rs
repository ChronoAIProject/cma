//! Source decisions for preparing a numbered Agent slot in the supervisor.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("start_agent_open_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct OpenSlotIdentity<'a> {
    pub operation: &'a str,
    pub workspace: &'a str,
    pub worktree_workspace: &'a str,
    pub worktree: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RetainedOpenSlot<'a> {
    pub identity: OpenSlotIdentity<'a>,
    pub cleanup: bool,
    pub refused_fence: Option<u64>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenSlotBinding {
    ResumeCleanup,
    ReadCleanupEvidence,
    Reuse,
    Create,
    Replace,
    Refuse,
}

/// Rule — Resume the old conflicting cleanup first. Reuse only the exact
/// original binding. A distinct checkout can replace a refused one only with
/// strictly newer authority and the original Workspace.
#[cfg_attr(verus_keep_ghost, verus_spec(action =>
    ensures open_slot_binding_result(request, previous, accepted, cleanup_evidence, can_resume, action),
))]
pub fn open_slot_binding(
    request: OpenSlotIdentity<'_>,
    previous: Option<RetainedOpenSlot<'_>>,
    accepted: u64,
    cleanup_evidence: Option<Option<(&str, &str)>>,
    can_resume: bool,
) -> OpenSlotBinding {
    use OpenSlotBinding::*;
    let Some(previous) = previous else {
        return match cleanup_evidence {
            None => ReadCleanupEvidence,
            Some(Some((operation, workspace)))
                if operation == request.operation && workspace == request.workspace =>
            {
                Refuse
            }
            Some(_) => Create,
        };
    };
    let old = previous.identity;
    let same_tree =
        old.worktree_workspace == request.worktree_workspace && old.worktree == request.worktree;
    if can_resume
        && previous.cleanup
        && old.workspace == request.workspace
        && !(old.operation == request.operation && same_tree)
    {
        return ResumeCleanup;
    }
    if old.operation == request.operation && old.workspace == request.workspace && same_tree {
        Reuse
    } else if old.workspace == request.workspace
        && old.worktree_workspace == request.worktree_workspace
        && !same_tree
        && matches!(previous.refused_fence, Some(refused) if refused < accepted)
    {
        Replace
    } else {
        Refuse
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum OpenCheckoutPreparation<'a, Refusal, Launch> {
    CheckoutRefused(&'a Refusal),
    ResumeCleanup,
    Early(&'a Launch),
    Stage,
    Publish,
}

/// Rule — A retained checkout refusal outranks cleanup. An unregistered
/// checkout may launch early only with a fresh Home, no writer and a launch plan.
#[cfg_attr(verus_keep_ghost, verus_spec(action =>
    ensures open_checkout_preparation_result(refusal, cleanup, registered, home, writer, fresh, launch, action),
))]
pub fn open_checkout_preparation<
    'a,
    Refusal,
    Registration,
    Home,
    Writer,
    StageCandidate,
    Launch,
>(
    refusal: Option<&'a Refusal>,
    cleanup: bool,
    registered: Option<&Registration>,
    home: Option<&Home>,
    writer: Option<&Writer>,
    fresh: Option<&StageCandidate>,
    launch: Option<&'a Launch>,
) -> OpenCheckoutPreparation<'a, Refusal, Launch> {
    use OpenCheckoutPreparation::*;
    match refusal {
        Some(refusal) => CheckoutRefused(refusal),
        None if cleanup => ResumeCleanup,
        None if registered.is_some() => Publish,
        None if home.is_none() && writer.is_none() && fresh.is_some() => match launch {
            Some(launch) => Early(launch),
            None => Stage,
        },
        None => Stage,
    }
}

/// Rule — A prepared Home carries its original material through to spawn.
/// A published Home needs only a writer claim.
#[cfg_attr(verus_keep_ghost, verus_spec(action =>
    ensures open_spawn_plan_result(pending, action),
))]
pub fn open_spawn_plan<Home>(pending: Option<Home>) -> OpenSpawnPlan<Home> {
    match pending {
        Some(home) => OpenSpawnPlan::FreshHome(home),
        None => OpenSpawnPlan::ClaimWriter,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum OpenSpawnPlan<Home> {
    FreshHome(Home),
    ClaimWriter,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum OpenConfirmation<Started, Refusal, Error> {
    Started(Started),
    Refused(Refusal),
    CleanUp(Error),
    Retry(Error),
}

/// Rule — Only a terminal launch error asks to clean up the exact prepared
/// slot. A fenced refusal or transient launch error keeps its original payload.
#[cfg_attr(verus_keep_ghost, verus_spec(action =>
    ensures open_confirmation_result(observed, action),
))]
pub fn open_confirmation<Started, Refusal, Error>(
    observed: Result<Result<Started, Refusal>, (bool, Error)>,
) -> OpenConfirmation<Started, Refusal, Error> {
    match observed {
        Ok(Ok(started)) => OpenConfirmation::Started(started),
        Ok(Err(refusal)) => OpenConfirmation::Refused(refusal),
        Err((true, error)) => OpenConfirmation::Retry(error),
        Err((false, error)) => OpenConfirmation::CleanUp(error),
    }
}

/// Rule — Retain Worktree checkout evidence only for a terminal indeterminate
/// add. All other errors retain their original classification and payload.
#[cfg_attr(verus_keep_ghost, verus_spec(retain =>
    ensures open_checkout_failure_result(code, retryable, retain),
))]
pub fn open_checkout_failure(code: &str, retryable: bool) -> bool {
    code == "worktree_add_indeterminate" && !retryable
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum OpenHomeAdoption<'a, Stage> {
    VerifyStage(&'a Stage),
    InspectFinal,
    MarkPopulated,
    Ready,
    Populate,
    Refuse,
}

/// Rule — Treat an overlapped Home stage as populated only after checking its
/// original adoption. Otherwise adopt only the exact inode observed on the
/// current Home filesystem, or populate the retained stage.
#[cfg_attr(verus_keep_ghost, verus_spec(action =>
    ensures open_home_adoption_result(overlapped, stage, adoption, final_inode, action),
))]
pub fn open_home_adoption<'a, Stage>(
    overlapped: bool,
    stage: Option<&'a Stage>,
    adoption: Option<(u64, bool)>,
    final_inode: Option<Option<u64>>,
) -> OpenHomeAdoption<'a, Stage> {
    use OpenHomeAdoption::*;
    if overlapped {
        return match (stage, adoption) {
            (Some(stage), Some(_)) => VerifyStage(stage),
            _ => Refuse,
        };
    }
    match adoption {
        Some((_, true)) => Ready,
        Some((expected, false)) => match final_inode {
            None => InspectFinal,
            Some(Some(final_inode)) if final_inode == expected => MarkPopulated,
            Some(_) => Populate,
        },
        None => Populate,
    }
}
