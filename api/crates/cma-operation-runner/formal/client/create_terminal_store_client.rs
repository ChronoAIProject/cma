use cma_operation_runner::fenced_timeout::create_terminal_store_rules::{
    create_forward_revision, create_reservation_recovery, create_slot_release_origin,
    CreatePublicationAttempt,
};
use cma_operation_runner::fenced_timeout::OperationResource;
use cma_sandbox_domain::{lease::{MajorOpKind, OpExecPhase}, status::SandboxStatus};
use vstd::prelude::*;

verus! {

pub fn check_create_forward_revision(
    actual: &str, expected: &str, phase: OpExecPhase, status: SandboxStatus,
    generation: u64, revision: u64,
) {
    let result = create_forward_revision(actual, expected, phase, status, generation, revision);
    let selected = create_forward_revision("sandbox", "sandbox", OpExecPhase::Executing, SandboxStatus::Provisioning, 1, u64::MAX - 1);
    let overflow = create_forward_revision("sandbox", "sandbox", OpExecPhase::Executing, SandboxStatus::Provisioning, 1, u64::MAX);
    let wrong_generation = create_forward_revision("sandbox", "sandbox", OpExecPhase::Executing, SandboxStatus::Provisioning, 2, 40);
    let ghost eligible = actual@ == expected@ && phase is Executing && status is Provisioning && generation == 1 && revision < u64::MAX;
    assert((result is Some <==> eligible) && (result matches Some(next) ==> next as int == revision as int + 1) && selected == Some(u64::MAX) && overflow is None && wrong_generation is None); // checks create_forward_revision_result with check_create_forward_revision in fenced_timeout::create_terminal_store::forward_revision_is_checked_under_the_original_parent
}

pub fn check_create_reservation_recovery(
    current: CreatePublicationAttempt<'_>, earlier: CreatePublicationAttempt<'_>,
) {
    proof {
        reveal_strlit("create");
        reveal_strlit("successor");
        reveal_strlit("original");
    }
    let inspected = create_reservation_recovery(current, earlier, None);
    let done = create_reservation_recovery(current, earlier, Some(false));
    let busy = create_reservation_recovery(current, earlier, Some(true));
    let now = CreatePublicationAttempt {
        operation: "create", member: "successor", fence: 2, epoch: 4, deadline_ms: 30_000,
    };
    let before = CreatePublicationAttempt {
        operation: "create", member: "original", fence: 1, epoch: 3, deadline_ms: 30_000,
    };
    let prior = create_reservation_recovery(now, before, Some(false));
    let wrong_deadline = create_reservation_recovery(now, CreatePublicationAttempt { deadline_ms: 30_001, ..before }, Some(false));
    let tied_other_holder = create_reservation_recovery(now, CreatePublicationAttempt { fence: 2, ..before }, None);
    assert((done is Recover ==> (inspected is CheckRunning && current.operation@ == earlier.operation@ && current.deadline_ms == earlier.deadline_ms)) && !(busy is Recover) && prior is Recover && wrong_deadline is Withhold && tied_other_holder is Withhold); // checks create_reservation_recovery_result with check_create_reservation_recovery in fenced_timeout::create_terminal_store::reservation_recovery_requires_current_or_older_custody_and_the_original_operation
}

pub fn check_create_slot_release_origin(
    resource: &OperationResource, kind: MajorOpKind, phase: OpExecPhase,
    operation: &str, admitted: u64, current: u64,
) {
    proof { reveal_strlit("create"); }
    let result = create_slot_release_origin(resource, kind, phase, operation, admitted, current);
    let original = create_slot_release_origin(&OperationResource::Sandbox, MajorOpKind::ProvisionSandbox, OpExecPhase::FencingRollback, "create", 17, 18);
    let invalid = create_slot_release_origin(&OperationResource::Sandbox, MajorOpKind::ClaimPreparedSandbox, OpExecPhase::FencingRollback, "create", 19, 18);
    let executing = create_slot_release_origin(&OperationResource::Sandbox, MajorOpKind::ClaimPreparedSandbox, OpExecPhase::Executing, "create", 17, 18);
    assert((result matches Some(identity) ==> identity.0@ == operation@ && identity.1 == admitted && admitted <= current) && (original matches Some(identity) && identity.0@ == "create"@ && identity.1 == 17) && invalid is None && executing is None); // checks create_slot_release_origin_result with check_create_slot_release_origin in fenced_timeout::create_terminal_store::rollback_releases_only_the_original_create_slot
}

}
