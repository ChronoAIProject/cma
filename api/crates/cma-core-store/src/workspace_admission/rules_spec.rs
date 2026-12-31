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

pub open spec fn repeated_admission_rule(
    stored: AdmittedIdentity<'_>, requested: AdmittedIdentity<'_>, reserved: Option<(&str, bool)>, repeats: bool,
) -> bool {
    repeats <==> same_owner_and_profile(stored, requested) && (reserved is Some ==> {
        &&& reserved->Some_0.1
        &&& stored.id@ == reserved->Some_0.0@
        &&& stored.name@ == requested.name@
        &&& stored.path@ == requested.path@
    })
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

pub open spec fn creation_cause(kind: AdmissionKind) -> CreationCause {
    if kind is Trigger { CreationCause::Trigger } else { CreationCause::Workspace }
}

pub open spec fn parent_effect_rule(kind: AdmissionKind, status: SandboxStatus, effect: ParentEffect) -> bool {
    &&& (kind is Profile ==> effect is Keep)
    &&& (!(kind is Profile) && status is Paused ==> effect == ParentEffect::Revive(creation_cause(kind)))
    &&& (!(kind is Profile) && !(status is Paused) ==> effect == ParentEffect::RecordActivity(creation_cause(kind)))
}

pub open spec fn insert_failure_rule(duplicate: bool, transient: bool, failure: InsertFailure) -> bool {
    &&& (duplicate ==> failure is Duplicate)
    &&& (!duplicate && transient ==> failure is Retry)
    &&& (!duplicate && !transient ==> failure is Driver)
}

pub open spec fn committed_admission_rule(workspace: bool, created: Option<()>, revival: Option<Option<()>>, committed: bool) -> bool {
    committed <==> workspace && created is Some && revival != Some(None::<()>)
}

}
