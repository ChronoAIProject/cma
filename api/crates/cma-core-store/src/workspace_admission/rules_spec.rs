verus! {

pub open spec fn fresh_admission_rule(workspace: SubmittedWorkspace<'_>, fresh: bool) -> bool {
    fresh <==> {
        &&& workspace.origin == workspace.kind
        &&& workspace.revision == 1
        &&& workspace.unclaimed
        &&& workspace.operation_fence is None
        &&& workspace.commit is None
        &&& workspace.ready_at is None
        &&& workspace.failure is None
        &&& workspace.removed_at is None
    }
}

pub open spec fn earlier_admission_rule(kind: AdmissionKind, origin: AdmissionKind, earlier: EarlierAdmission) -> bool {
    &&& (kind is Manual ==> earlier is Skip)
    &&& (!(kind is Manual) && origin is Manual ==> earlier is Refuse)
    &&& (!(kind is Manual) && !(origin is Manual) ==> earlier is Read)
}

pub open spec fn same_owner_and_profile(stored: AdmittedIdentity<'_>, requested: AdmittedIdentity<'_>) -> bool {
    &&& stored.owner@ == requested.owner@
    &&& stored.profile@ == requested.profile@
    &&& stored.profile_revision == requested.profile_revision
    &&& stored.profile_digest@ == requested.profile_digest@
}

/// The Profiles are compared only for a reserved Workspace whose other fields agree. The comparison then has one
/// answer.
#[verifier::prophetic]
pub open spec fn reserved_profile_answers<'a, P, F: Fn(&'a P, &'a P) -> bool>(
    stored: AdmittedIdentity<'_>, requested: AdmittedIdentity<'_>, reserved: Option<ReservedWorkspace<'a, P>>,
    same_profile: F,
) -> bool {
    match reserved {
        None => true,
        Some(reserved) => same_owner_and_profile(stored, requested) && stored.id@ == reserved.id@
            && stored.name@ == requested.name@ && stored.path@ == requested.path@
            ==> crate::rules::answers_one_result_for(same_profile, reserved.stored, reserved.requested),
    }
}

#[verifier::prophetic]
pub open spec fn repeated_admission_rule<'a, P, F: Fn(&'a P, &'a P) -> bool>(
    stored: AdmittedIdentity<'_>, requested: AdmittedIdentity<'_>, reserved: Option<ReservedWorkspace<'a, P>>,
    same_profile: F, repeats: bool,
) -> bool {
    match reserved {
        None => repeats <==> same_owner_and_profile(stored, requested),
        Some(reserved) => if same_owner_and_profile(stored, requested) && stored.id@ == reserved.id@
            && stored.name@ == requested.name@ && stored.path@ == requested.path@ {
            (same_profile.ensures((reserved.stored, reserved.requested), true) && repeats)
                || (same_profile.ensures((reserved.stored, reserved.requested), false) && !repeats)
        } else {
            !repeats
        },
    }
}

pub open spec fn admission_kind_rule(profile: bool, trigger: bool, lifecycle: bool, kind: AdmissionKind) -> bool {
    &&& (kind is Profile <==> profile)
    &&& (kind is Trigger <==> trigger && !profile)
    &&& (kind is Lifecycle <==> lifecycle && !profile && !trigger)
}

pub open spec fn profile_check_rule(
    catalogue: bool, origin: AdmissionKind, published: Option<bool>, next: ProfileCheck,
) -> bool {
    &&& (next is Accepted <==> !catalogue || (!(origin is Trigger) && published == Some(true)))
    &&& (next is RequireFrozen <==> catalogue && (origin is Trigger || published == Some(false)))
}

/// Only a stored Workspace is compared. The comparison then has one answer.
#[verifier::prophetic]
pub open spec fn stored_workspace_answers<'a, W, F: Fn(&'a W, &'a W) -> bool>(
    stored: Option<&'a W>, expected: &'a W, equal: F,
) -> bool {
    stored matches Some(row) ==> crate::rules::answers_one_result_for(equal, row, expected)
}

#[verifier::prophetic]
pub open spec fn stored_workspace_rule<'a, W, F: Fn(&'a W, &'a W) -> bool>(
    stored: Option<&'a W>, expected: &'a W, equal: F, found: bool,
) -> bool {
    match stored {
        None => !found,
        Some(stored) => (equal.ensures((stored, expected), true) && found)
            || (equal.ensures((stored, expected), false) && !found),
    }
}

pub open spec fn lifecycle_origin_rule(origin: LifecycleOrigin<'_>, operation: &str, belongs: bool) -> bool {
    &&& (origin.operation is Some ==> belongs == (origin.operation->Some_0@ == operation@))
    &&& (origin.operation is None ==> belongs == {
        &&& origin.profile_index == Some(0u16)
        &&& origin.sandbox_operation is Some
        &&& origin.sandbox_operation->Some_0@ == operation@
    })
}

pub open spec fn published_profile_rule(origin: AdmissionKind, read: bool) -> bool {
    read <==> !(origin is Trigger)
}

pub open spec fn free_name_rule(holder: Option<()>, free: bool) -> bool {
    free <==> holder is None
}

pub open spec fn workspace_limit_rule(live: u64, maximum: u8, refusal: Option<u8>) -> bool {
    &&& (live < maximum ==> refusal is None)
    &&& (live >= maximum ==> refusal == Some(if live > 255 { 255u8 } else { live as u8 }))
}

pub open spec fn parent_effect_rule<C>(
    kind: AdmissionKind, status: SandboxStatus, by_trigger: C, by_workspace: C, effect: ParentEffect<C>,
) -> bool {
    let cause = if kind is Trigger { by_trigger } else { by_workspace };
    &&& (kind is Profile ==> effect is Keep)
    &&& (!(kind is Profile) && status is Paused ==> effect == ParentEffect::Revive(cause))
    &&& (!(kind is Profile) && !(status is Paused) ==> effect == ParentEffect::RecordActivity(cause))
}

pub open spec fn insert_failure_rule(duplicate: bool, transient: bool, failure: InsertFailure) -> bool {
    &&& (duplicate ==> failure is Duplicate)
    &&& (!duplicate && transient ==> failure is Retry)
    &&& (!duplicate && !transient ==> failure is Driver)
}

pub open spec fn committed_admission_rule(workspace: bool, created: Option<()>, revival: Option<Option<()>>, committed: bool) -> bool {
    committed <==> workspace && created is Some && revival != Some(None::<()>)
}

pub open spec fn committed_workspace_notice_rule<W>(receipt: CommittedWorkspace<W>, result: (W, bool, [Option<WorkspaceNotice>; 2])) -> bool {
    match receipt {
        CommittedWorkspace::Existing(workspace) => {
            &&& result.0 == workspace && !result.1
            &&& result.2@[0] is None && result.2@[1] is None
        },
        CommittedWorkspace::Created { workspace, revived } => {
            &&& result.0 == workspace && result.1
            &&& if revived { result.2@[0] == Some(WorkspaceNotice::Sandbox) } else { result.2@[0] is None }
            &&& result.2@[1] == Some(WorkspaceNotice::Workspace)
        },
    }
}

}
