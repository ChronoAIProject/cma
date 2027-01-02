use cma_sandbox_contract::native_pool::NativePoolMember;
use cma_operation_runner::fenced_timeout::provision_sandbox_rules::{
    provision_allocation_action, provision_bootstrap_entry, provision_checkpoint_member, provision_checkpoint_member_match, provision_clone_depth, provision_forward_action, provision_home_inventory, provision_home_inventory_match, provision_home_readback, provision_home_send, provision_rollback_dispatch, provision_rollback_entry,
    provision_sandbox_executes, provision_uses_issuer, ProvisionBootstrapAuthority, ProvisionCredentialSource, ProvisionHomeMode, ProvisionHomeGrant, ProvisionHomeReadback, ProvisionHomeRequest, ProvisionHomeSend, ProvisionHomeSelection,
    ProvisionAllocationAction, ProvisionAllocationObservation, ProvisionJournalWrite,
    ProvisionBootstrap, ProvisionForwardAction, ProvisionForwardObservation, ProvisionWorkspace,
    ProvisionRollbackAction as Action, ProvisionRollbackObservation,
};
use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};
use cma_sandbox_domain::status::SandboxStatus;
use vstd::prelude::*;

verus! {

pub fn check_provision_entry(kind: MajorOpKind, phase: OpExecPhase) {
    let enter = provision_sandbox_executes(kind, phase);
    let cold = provision_sandbox_executes(MajorOpKind::ProvisionSandbox, OpExecPhase::Executing);
    let prepared = provision_sandbox_executes(MajorOpKind::ClaimPreparedSandbox, OpExecPhase::Executing);
    let rollback = provision_sandbox_executes(MajorOpKind::ProvisionSandbox, OpExecPhase::FencingRollback);
    assert((enter ==> (kind is ProvisionSandbox && phase is Executing)) && cold && !prepared && !rollback); // checks provision_sandbox_executes_result with provision_sandbox_client::check_provision_entry in fenced_timeout::provision_sandbox::provision_refuses_foreign_kind_and_rollback
}

pub fn check_provision_bootstrap_entry(observed: ProvisionBootstrapAuthority<'_>) {
    let allowed = provision_bootstrap_entry(observed);
    let authority = ProvisionBootstrapAuthority {
        status: SandboxStatus::Provisioning,
        parent_sandbox: "original",
        claimed_sandbox: "original",
        sandbox_resource: true,
        kind: MajorOpKind::ProvisionSandbox,
        phase: OpExecPhase::Executing,
        operation_id: "first",
        origin_fence: 3,
        write_fence: 5,
        credential_generation: Some(1),
    };
    proof {
        reveal_strlit("original"); reveal_strlit("first"); reveal_strlit("replacement");
    }
    let original = provision_bootstrap_entry(authority);
    let foreign = provision_bootstrap_entry(ProvisionBootstrapAuthority {
        parent_sandbox: "replacement", ..authority
    });
    assert((allowed ==> observed.parent_sandbox@ == observed.claimed_sandbox@) && original && !foreign); // checks provision_bootstrap_entry_result with provision_sandbox_client::check_provision_bootstrap_entry in fenced_timeout::provision_sandbox::provision_bootstrap_binds_parent_and_current_authority
    assert(allowed ==> observed.status is Provisioning && observed.sandbox_resource
        && observed.kind is ProvisionSandbox && observed.phase is Executing
        && observed.operation_id@.len() > 0 && 0 < observed.origin_fence <= observed.write_fence
        && observed.credential_generation == Some(1));
}

pub fn check_provision_credential_source(source: ProvisionCredentialSource) {
    let issues = provision_uses_issuer(source);
    let default = provision_uses_issuer(ProvisionCredentialSource::Managed);
    let connection = provision_uses_issuer(ProvisionCredentialSource::ManagedConnection);
    let provided = provision_uses_issuer(ProvisionCredentialSource::Provided);
    let binding = provision_uses_issuer(ProvisionCredentialSource::Binding);
    assert((source is Binding ==> !issues) && default && connection && !provided && !binding); // checks provision_uses_issuer_result with provision_sandbox_client::check_provision_credential_source in fenced_timeout::provision_sandbox::provision_binds_before_acquiring_credentials
}

pub fn check_provision_clone_depth(recorded: Option<u32>, configured: u32) {
    let used = provision_clone_depth(recorded, configured);
    let pinned = provision_clone_depth(Some(11), 42);
    let configured_only = provision_clone_depth(None, 42);
    assert((recorded matches Some(depth) ==> used == depth) && pinned == 11 && configured_only == 42); // checks provision_clone_depth_result with provision_sandbox_client::check_provision_clone_depth in fenced_timeout::provision_sandbox::provision_carries_admitted_plan_into_bootstrap
}

pub fn check_provision_rollback_entry(kind: MajorOpKind) {
    let allowed = provision_rollback_entry(kind);
    let cold = provision_rollback_entry(MajorOpKind::ProvisionSandbox);
    let prepared = provision_rollback_entry(MajorOpKind::ClaimPreparedSandbox);
    assert(allowed == (kind is ProvisionSandbox) && cold && !prepared); // checks provision_rollback_entry_result with provision_sandbox_client::check_provision_rollback_entry in fenced_timeout::provision_sandbox::provision_rollback_refuses_foreign_kinds
}

pub fn check_provision_rollback_dispatch(detached: u64, guard: u64, present: bool) {
    use ProvisionRollbackObservation as Observation;

    let exact_detached = provision_rollback_dispatch::<u64, u64>(Observation::Detached(Some(detached)));
    let concrete = provision_rollback_dispatch::<u64, u64>(Observation::Detached(Some(42)));
    let ghost carries_original = (exact_detached matches Action::FenceDetached(value) && value == detached)
        && (concrete matches Action::FenceDetached(42));
    assert(carries_original); // checks provision_rollback_dispatch_result with provision_sandbox_client::check_provision_rollback_dispatch in fenced_timeout::provision_sandbox::provision_rollback_keeps_read_order_and_exclusive_fence
    let journal = provision_rollback_dispatch::<u64, u64>(Observation::Journal(present));
    let initial_detached = provision_rollback_dispatch::<u64, u64>(Observation::InitialDetached(present));
    let initial_guard = provision_rollback_dispatch::<u64, u64>(Observation::InitialGuard(present));
    assert(if present {
        journal is CheckPlacement && initial_detached is CheckPlacement && initial_guard is CheckPlacement
    } else {
        journal is ReadInitialDetached && initial_detached is ReadInitialGuard && initial_guard is ConfirmLocal
    });
    let misplaced = provision_rollback_dispatch::<u64, u64>(Observation::Placement(false));
    let placed = provision_rollback_dispatch::<u64, u64>(Observation::Placement(true));
    let unsent = provision_rollback_dispatch::<u64, u64>(Observation::Unsent(true));
    let possible = provision_rollback_dispatch::<u64, u64>(Observation::Unsent(false));
    assert((misplaced matches Action::Finish(false)) && placed is ConfirmUnsent
        && (unsent matches Action::Finish(true)) && possible is ReadDetached);
    let no_detached = provision_rollback_dispatch::<u64, u64>(Observation::Detached(None));
    let exact_guard = provision_rollback_dispatch::<u64, u64>(Observation::Guard(Some(guard)));
    let provider = provision_rollback_dispatch::<u64, u64>(Observation::Guard(None));
    assert(no_detached is ReadGuard
        && (exact_guard matches Action::FenceGuard(value) && value == guard) && provider is FenceProvider);
    let proved = provision_rollback_dispatch::<u64, u64>(Observation::Fenced(true));
    let refused = provision_rollback_dispatch::<u64, u64>(Observation::Fenced(false));
    assert(proved is RecheckPlacement && (refused matches Action::Finish(false)));
}

pub fn check_provision_home_inventory(target: ProvisionHomeRequest<'_>, rows: &[ProvisionHomeRequest<'_>]) {
    let selected = provision_home_inventory(target, rows);
    let ghost exact = match selected {
        ProvisionHomeSelection::Unique(i) => i < rows@.len()
            && rows@[i as int].sandbox@ == target.sandbox@ && rows@[i as int].volume@ == target.volume@,
        _ => !matches!(selected, ProvisionHomeSelection::Unique(_)),
    };
    assert(exact && (rows@.len() == 0 ==> !(selected is Duplicate))); // checks provision_home_inventory_result with provision_sandbox_client::check_provision_home_inventory in fenced_timeout::provision_sandbox::provision_home_inventory_requires_one_exact_row
    proof {
        reveal_strlit("s"); reveal_strlit("v"); reveal_strlit("x");
    }
    let target = ProvisionHomeRequest {
        sandbox: "s", volume: "v", mode: ProvisionHomeMode::LegacySnapshot,
        storage_class: "s", capacity_gib: 16, template_name: "v",
        template_generation: "v", scope: None,
    };
    let nonmatching = ProvisionHomeRequest { volume: "x", ..target };
    let unique_rows = [nonmatching, target];
    let missing_rows = [nonmatching];
    let duplicate_rows = [target, target];
    let unique_rows = unique_rows.as_slice();
    let missing_rows = missing_rows.as_slice();
    let duplicate_rows = duplicate_rows.as_slice();
    let unique = provision_home_inventory(target, unique_rows);
    let missing = provision_home_inventory(target, missing_rows);
    let duplicate = provision_home_inventory(target, duplicate_rows);
    assert(unique_rows@ =~= seq![nonmatching, target]);
    assert(missing_rows@ =~= seq![nonmatching]);
    assert(duplicate_rows@ =~= seq![target, target]);
    assert(provision_home_inventory_match(target, unique_rows@, 1));
    assert(provision_home_inventory_match(target, duplicate_rows@, 0));
    assert(provision_home_inventory_match(target, duplicate_rows@, 1));
    assert(unique matches ProvisionHomeSelection::Unique(1));
    assert(missing is Missing);
    assert(duplicate is Duplicate);
}

pub fn check_provision_home_readback(target: ProvisionHomeRequest<'_>, rows: &[ProvisionHomeRequest<'_>]) {
    let qualified = provision_home_readback(target, rows);
    let ghost capacity_preserved = match qualified {
        ProvisionHomeReadback::Validate(index) =>
            index < rows@.len() && rows@[index as int].capacity_gib == target.capacity_gib,
        _ => !matches!(qualified, ProvisionHomeReadback::Validate(_)),
    };
    assert(capacity_preserved); // checks provision_home_readback_result with provision_sandbox_client::check_provision_home_readback in fenced_timeout::provision_sandbox::provision_home_readback_requires_the_complete_request
    proof {
        reveal_strlit("sandbox"); reveal_strlit("volume"); reveal_strlit("scope");
    }
    let target = ProvisionHomeRequest {
        sandbox: "sandbox", volume: "volume", mode: ProvisionHomeMode::LegacySnapshot,
        storage_class: "scope", capacity_gib: 16, template_name: "scope",
        template_generation: "scope", scope: Some("scope"),
    };
    let changed = ProvisionHomeRequest { capacity_gib: 17, ..target };
    let same_rows = [target];
    let changed_rows = [changed];
    let same_rows = same_rows.as_slice();
    let changed_rows = changed_rows.as_slice();
    let same = provision_home_readback(target, same_rows);
    let different = provision_home_readback(target, changed_rows);
    assert(same_rows@ =~= seq![target]);
    assert(changed_rows@ =~= seq![changed]);
    assert(provision_home_inventory_match(target, same_rows@, 0));
    assert(provision_home_inventory_match(target, changed_rows@, 0));
    assert(same matches ProvisionHomeReadback::Validate(0));
    assert(different is Conflict);
}

pub fn check_provision_forward_action(parent: u64, workspace: u64, roster: u64, plan: u64, error: u64) {
    use ProvisionForwardAction as Forward;
    use ProvisionForwardObservation as Observed;
    let refused = provision_forward_action::<u64, u64, u64, u64, u64, u64, u64>(
        Observed::Bound(parent, ProvisionWorkspace { workspace, roster }, plan, Err(error)),
    );
    let literal = provision_forward_action::<u64, u64, u64, u64, u64, u64, u64>(
        Observed::Bound(1, ProvisionWorkspace { workspace: 2, roster: 3 }, 4, Err(5)),
    );
    let accepted = provision_forward_action::<u64, u64, u64, u64, u64, u64, u64>(
        Observed::Bound(1, ProvisionWorkspace { workspace: 2, roster: 3 }, 4, Ok(Some(6))),
    );
    assert((refused matches Forward::ReturnError(actual) && actual == error) && (literal matches Forward::ReturnError(5)) && (accepted matches Forward::ReadCredentialSource(1, ProvisionWorkspace { workspace: 2, roster: 3 }, ProvisionBootstrap { plan: 4, freshly_bound: Some(6) }))); // checks provision_forward_action_result with provision_sandbox_client::check_provision_forward_action in fenced_timeout::provision_sandbox::provision_carries_admitted_plan_into_bootstrap
}

pub fn check_provision_checkpoint_member(target: (&str, &str), members: &[NativePoolMember]) {
    let present = provision_checkpoint_member(target, members);
    let original = NativePoolMember {
        name: "original".to_string(), uid: "uid".to_string(), pvc_uid: None,
    };
    let replacement = NativePoolMember {
        name: "original".to_string(), uid: "replacement".to_string(), pvc_uid: None,
    };
    let yes = [original];
    let no = [replacement];
    let yes = yes.as_slice();
    let no = no.as_slice();
    let exact = provision_checkpoint_member(("original", "uid"), yes);
    let foreign = provision_checkpoint_member(("original", "uid"), no);
    let empty: [NativePoolMember; 0] = [];
    let empty = empty.as_slice();
    let absent = provision_checkpoint_member(("original", "uid"), empty);
    proof {
        reveal_strlit("original"); reveal_strlit("uid"); reveal_strlit("replacement");
        assert(yes@.len() == 1 && no@.len() == 1);
        assert(provision_checkpoint_member_match(("original", "uid"), yes@, 0));
        assert(forall|i: int| !#[trigger] provision_checkpoint_member_match(("original", "uid"), no@, i));
    }
    assert((members@.len() == 0 ==> !present) && !absent && exact && !foreign); // checks provision_checkpoint_member_result with provision_sandbox_client::check_provision_checkpoint_member in fenced_timeout::provision_sandbox::provision_checkpoint_requires_name_and_uid_on_one_member
}
pub fn check_provision_allocation_action(reservation: u64, error: u64) {
    use ProvisionAllocationAction as Action;
    use ProvisionAllocationObservation as Observed;
    let journal = provision_allocation_action::<u64, u64>(
        Observed::JournalWrite(Some(reservation), ProvisionJournalWrite::Refused),
    );
    let applied = provision_allocation_action::<u64, u64>(
        Observed::PlainWrite(Some(11), Ok(())),
    );
    let denied = provision_allocation_action::<u64, u64>(
        Observed::JournalWrite(Some(11), ProvisionJournalWrite::Unavailable(error)),
    );
    assert((journal matches Action::ConfirmPlain(Some(original)) && original == reservation) && (applied matches Action::BindPlain(Some(11))) && (denied matches Action::Refuse(actual) && actual == error)); // checks provision_allocation_action_result with provision_sandbox_client::check_provision_allocation_action in fenced_timeout::provision_sandbox::provision_allocation_route_preserves_the_original_preview
}

pub fn check_provision_home_send(plan: u64, acknowledgement: u64, error: u64) {
    let granted = provision_home_send::<u64, u64, u64>(plan, Ok(Some(ProvisionHomeGrant::First)));
    let observed = provision_home_send::<u64, u64, u64>(17, Ok(Some(ProvisionHomeGrant::Observe)));
    let read = provision_home_send::<u64, u64, u64>(plan, Ok(Some(ProvisionHomeGrant::Accepted(acknowledgement))));
    let uncertain = provision_home_send::<u64, u64, u64>(plan, Err(error));
    assert((granted matches ProvisionHomeSend::Finish(original) && original == plan) && (observed matches ProvisionHomeSend::Observe(17)) && (read matches ProvisionHomeSend::ReadAcknowledged(original, ack) && original == plan && ack == acknowledgement) && (uncertain matches ProvisionHomeSend::Refuse(actual) && actual == error)); // checks provision_home_send_result with provision_sandbox_client::check_provision_home_send in fenced_timeout::provision_sandbox::provision_home_send_requires_this_invocations_fresh_grant
}

}
