use cma_sandbox_contract::native_pool::NativePoolMember;
use cma_operation_runner::fenced_timeout::provision_sandbox_rules::{
    provision_allocation_action, provision_bootstrap_entry, provision_checkpoint_member, provision_checkpoint_member_match, provision_clone_depth, provision_forward_action, provision_home_inventory, provision_home_inventory_match, provision_home_readback, provision_home_send, provision_rollback_dispatch, provision_rollback_entry, provision_runtime_boot,
    provision_sandbox_executes, provision_uses_issuer, ProvisionBootstrapAuthority, ProvisionCredentialSource, ProvisionHomeMode, ProvisionHomeGrant, ProvisionHomeReadback, ProvisionHomeRequest, ProvisionHomeSend, ProvisionHomeSelection,
    ProvisionAllocationAction, ProvisionAllocationObservation, ProvisionJournalWrite,
    ProvisionBootstrap, ProvisionForwardAction, ProvisionForwardObservation, ProvisionWorkspace,
    ProvisionRollbackAction as Action, ProvisionRollbackObservation,
};
use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};
use cma_sandbox_domain::runtime_binding::RuntimeBinding;
use cma_operation_runner::fenced_timeout::provision_sandbox_rules::{
    provision_bootstrap_receipt, provision_home_ack_requires_verify, provision_roster,
    ProvisionBootstrapPlan, ProvisionBootstrapReadback, ProvisionBootstrapRefusal,
    ProvisionBootstrapRequestAction, ProvisionBootstrapRequestObservation, ProvisionHomeReceipt,
    ProvisionRollbackHome, ProvisionRosterAction, ProvisionRosterObservation,
    provision_bootstrap_request_action, provision_rollback_home,
    provision_progress_timestamp, provision_progress_write, ProvisionProgressAction,
    provision_credential, provision_home_capture, ProvisionCredentialAction,
    ProvisionCredentialObservation, ProvisionHomeCaptureAction, ProvisionHomeCaptureObservation,
    ProvisionProgressWrite,
    provision_warm_pool_entry, ProvisionWarmPoolAction, ProvisionWarmPoolEntry,
    provision_execution_entry, ProvisionExecutionAction,
    provision_home_prepare, ProvisionHomePrepareAction, ProvisionHomePrepareObservation,
    provision_warm_pool_selection, ProvisionWarmPoolObservation, ProvisionWarmPoolSelection,
    provision_bootstrap_parent, ProvisionBootstrapParentAction, ProvisionBootstrapParentObservation,
    provision_bootstrap_send, ProvisionBootstrapSendAction, ProvisionBootstrapSendObservation,
    provision_issuance, ProvisionIssuanceAction, ProvisionIssuanceObservation,
    provision_issuance_refusal, ProvisionIssuanceFailure, ProvisionIssuanceRefusal,
    provision_retained_warm_home, ProvisionRetainedWarmHome, ProvisionWarmHomeRecovery,
    provision_home_merge, ProvisionHomeMerge, ProvisionHomeMergeAction,
    provision_home_recheck, ProvisionHomeRecheck, ProvisionHomeRecheckAction,
    provision_release_selection, ProvisionReleaseAction, ProvisionReleaseSelection,
    provision_native_home_retry, ProvisionNativeHomeRetry, ProvisionNativeHomeRetryAction,
};
use cma_operation_runner::fenced_timeout::Confirmed;
use cma_sandbox_domain::status::SandboxStatus;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_provision_retained_warm_home(detached: u64, guard: u32, error: u8) {
    use ProvisionRetainedWarmHome as Retained;
    use ProvisionWarmHomeRecovery as Action;

    let absent = provision_retained_warm_home::<u64, u32, u8>(Ok(None));
    let home = provision_retained_warm_home::<u64, u32, u8>(Ok(Some(Retained::Detached(detached))));
    let guarded = provision_retained_warm_home::<u64, u32, u8>(Ok(Some(Retained::Guarded(guard))));
    let failed = provision_retained_warm_home::<u64, u32, u8>(Err(error));
    assert(absent == Ok(Action::SelectFresh) && home == Ok(Action::SaveDetached(detached)) && guarded == Ok(Action::ReuseGuard(guard)) && failed == Err(error)); // checks provision_retained_warm_home_result with provision_sandbox_client::check_provision_retained_warm_home in fenced_timeout::provision_sandbox::provision_warm_home_recovery_keeps_detached_and_guarded_authority
}

pub fn check_provision_home_merge(parent: u64, time: &str, earlier: &str, latest: u64) {
    use ProvisionHomeMerge as Observation;
    use ProvisionHomeMergeAction as Action;

    let equal = provision_home_merge::<u64>(Observation::Order {
        observed_revision: latest, current_revision: latest, observed_activity: time, current_activity: time,
    });
    let old = provision_home_merge::<u64>(Observation::Order {
        observed_revision: 2, current_revision: 1, observed_activity: time, current_activity: time,
    });
    let retained = provision_home_merge(Observation::Preimage { current: parent, unchanged: true });
    let changed = provision_home_merge(Observation::Preimage { current: parent, unchanged: false });
    assert(equal is ComparePreimage && old is Refuse && retained == Action::Retain(parent) && changed is Refuse); // checks provision_home_merge_result with provision_sandbox_client::check_provision_home_merge in fenced_timeout::provision_sandbox::provision_home_merge_refuses_older_or_changed_parents
    let activity_regressed = provision_home_merge::<u64>(Observation::Order {
        observed_revision: latest, current_revision: latest, observed_activity: time, current_activity: earlier,
    });
    assert(cma_operation_runner::writer::lexically_before(earlier.spec_bytes(), time.spec_bytes()) ==> activity_regressed is Refuse);
}

pub fn check_provision_home_recheck(now: i64, parent: u32, error: u64) {
    use ProvisionHomeRecheck as Observation;
    use ProvisionHomeRecheckAction as Action;

    let clock = provision_home_recheck::<u32, u64>(Observation::Clock(Ok(now)));
    let clock_error = provision_home_recheck::<u32, _>(Observation::Clock(Err(error)));
    let parent_error = provision_home_recheck::<u32, _>(Observation::Parent(now, Err(error)));
    let lost = provision_home_recheck::<u32, u64>(Observation::Parent(now, Ok(None)));
    let changed = provision_home_recheck::<u32, u64>(Observation::Parent(now, Ok(Some((parent, false, false)))));
    let bound = provision_home_recheck::<u32, u64>(Observation::Parent(now, Ok(Some((parent, true, true)))));
    let current = provision_home_recheck::<u32, u64>(Observation::Parent(now, Ok(Some((parent, false, true)))));
    let no_lease = provision_home_recheck::<u32, u64>(Observation::Lease { now_ms: now, ends: None });
    let equality = provision_home_recheck::<u32, u64>(Observation::Lease { now_ms: 10, ends: Some((20, 10)) });
    let positive = provision_home_recheck::<u32, u64>(Observation::Lease { now_ms: 10, ends: Some((13, 14)) });
    assert(clock == Action::ReadParent(now) && clock_error == Action::RefuseRead(error) && parent_error == Action::RefuseRead(error) && lost is LoseCustody && changed is Retry && bound is Retry && current == Action::ReadLease(parent, now) && no_lease is LoseCustody && equality == Action::SetTimer(Some(0)) && positive == Action::SetTimer(Some(3))); // checks provision_home_recheck_result with provision_sandbox_client::check_provision_home_recheck in fenced_timeout::provision_sandbox::provision_home_recheck_uses_the_earlier_deadline_with_zero_at_equality
    let past = provision_home_recheck::<u32, u64>(Observation::Lease { now_ms: 11, ends: Some((10, 20)) });
    assert(past == Action::SetTimer(None));
}

pub fn check_provision_release_selection(original: u64, configured: u64, chosen: &str, version: &str, requested: &str) {
    use ProvisionReleaseAction as Action;
    let matched = provision_release_selection(ProvisionReleaseSelection {
        admitted: Some((original, chosen, true)),
        configured: Some(configured), configured_version: version,
        explicit_image: Some(requested), home_reservation: true, has_lane_revisions: true,
    });
    proof { reveal_strlit(""); }
    let fallback = provision_release_selection(ProvisionReleaseSelection {
        admitted: Some((original, chosen, false)),
        configured: Some(configured), configured_version: version,
        explicit_image: Some(""), home_reservation: true, has_lane_revisions: true,
    });
    let reserved_home = provision_release_selection(ProvisionReleaseSelection {
        admitted: None, configured: Some(configured), configured_version: version,
        explicit_image: None, home_reservation: true, has_lane_revisions: true,
    });
    let old = provision_release_selection(ProvisionReleaseSelection {
        admitted: None, configured: Some(configured), configured_version: version,
        explicit_image: None, home_reservation: false, has_lane_revisions: true,
    });
    let explicit = provision_release_selection(ProvisionReleaseSelection {
        admitted: Some((original, chosen, false)), configured: Some(configured), configured_version: version,
        explicit_image: Some(requested), home_reservation: true, has_lane_revisions: true,
    });
    assert((requested@.len() > 0 ==> (matched matches Action::Use(Some(release), image) && release == original && image@ == version@)) && (chosen@.len() > 0 ==> (fallback matches Action::Use(Some(release), image) && release == original && image@ == chosen@)) && (reserved_home matches Action::CheckCurrent(release, image) && release == configured && image@ == version@) && old is ReserveLegacy && (requested@.len() > 0 ==> (explicit matches Action::Use(Some(release), image) && release == configured && image@ == version@))); // checks provision_release_selection_result with provision_sandbox_client::check_provision_release_selection in fenced_timeout::provision_sandbox::provision_release_uses_the_original_image_before_legacy_pin
    let home_without_release = provision_release_selection::<u64>(ProvisionReleaseSelection {
        admitted: None, configured: None, configured_version: version,
        explicit_image: None, home_reservation: true, has_lane_revisions: false,
    });
    let unversioned = provision_release_selection(ProvisionReleaseSelection {
        admitted: None, configured: Some(configured), configured_version: version,
        explicit_image: None, home_reservation: false, has_lane_revisions: false,
    });
    assert((home_without_release matches Action::Use(None, image) && image@ == version@) && (unversioned matches Action::Use(Some(release), image) && release == configured && image@ == version@));
}

pub fn check_provision_native_home_retry(failure: u64, configured: u32, class: u8) {
    use ProvisionNativeHomeRetry as Observation;
    use ProvisionNativeHomeRetryAction as Action;
    let unchanged = provision_native_home_retry::<u64, u32, u8>(Observation::Classified { failure, retryable: false, claim_pending: true });
    let candidate = provision_native_home_retry::<u64, u32, u8>(Observation::Classified { failure, retryable: true, claim_pending: false });
    let ordinary = provision_native_home_retry::<u64, u32, u8>(Observation::Home { failure, unresolved_native: true, claim_pending: false, configured });
    let pending = provision_native_home_retry::<u64, u32, u8>(Observation::Home { failure, unresolved_native: true, claim_pending: true, configured });
    let settled = provision_native_home_retry::<u64, u32, u8>(Observation::Home { failure, unresolved_native: false, claim_pending: true, configured });
    let skip = provision_native_home_retry::<u64, u32, u8>(Observation::Class { class: None, configured, one_second: 1000, configured_below_cap: false });
    let short = provision_native_home_retry::<u64, u32, u8>(Observation::Class { class: Some(class), configured, one_second: 1000, configured_below_cap: true });
    let capped = provision_native_home_retry::<u64, u32, u8>(Observation::Class { class: Some(class), configured, one_second: 1000, configured_below_cap: false });
    assert(unchanged == Action::Return(failure) && candidate == Action::ReadHome(failure, false) && ordinary == Action::FromStart(configured) && pending is ReadClass && settled == Action::Return(failure) && skip == Action::FromStart(configured) && short == Action::FromObservation(configured, class) && capped == Action::FromObservation(1000, class)); // checks provision_native_home_retry_result with provision_sandbox_client::check_provision_native_home_retry in fenced_timeout::provision_sandbox::provision_native_home_retry_anchors_only_qualified_pending_claims_at_observation
}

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
    let empty: [ProvisionHomeRequest; 0] = [];
    let absent = provision_home_readback(target, empty.as_slice());
    assert(same_rows@ =~= seq![target]);
    assert(changed_rows@ =~= seq![changed]);
    assert(provision_home_inventory_match(target, same_rows@, 0));
    assert(provision_home_inventory_match(target, changed_rows@, 0));
    assert(same matches ProvisionHomeReadback::Validate(0));
    assert(different is Conflict);
    assert(absent is Missing);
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
    let admit = provision_forward_action::<u64, u64, u64, u64, u64, u64, u64>(Observed::Start(MajorOpKind::ProvisionSandbox, OpExecPhase::Executing));
    let foreign = provision_forward_action::<u64, u64, u64, u64, u64, u64, u64>(Observed::Start(MajorOpKind::ClaimPreparedSandbox, OpExecPhase::Executing));
    let seeded = provision_forward_action::<u64, u64, u64, u64, u64, u64, u64>(Observed::Admitted(Ok((parent, workspace))));
    let rostered = provision_forward_action::<u64, u64, u64, u64, u64, u64, u64>(Observed::Roster(parent, workspace, Ok(roster)));
    let planned = provision_forward_action::<u64, u64, u64, u64, u64, u64, u64>(
        Observed::Plan(parent, ProvisionWorkspace { workspace, roster }, Ok(plan)),
    );
    let managed = provision_forward_action::<u64, u64, u64, u64, u64, u64, u64>(
        Observed::CredentialSource(parent, ProvisionWorkspace { workspace, roster }, ProvisionBootstrap { plan, freshly_bound: Some(parent) }, ProvisionCredentialSource::Managed),
    );
    let supplied = provision_forward_action::<u64, u64, u64, u64, u64, u64, u64>(
        Observed::CredentialSource(parent, ProvisionWorkspace { workspace, roster }, ProvisionBootstrap { plan, freshly_bound: None }, ProvisionCredentialSource::Binding),
    );
    let credentialed = provision_forward_action::<u64, u64, u64, u64, u64, u64, u64>(
        Observed::Credential(ProvisionWorkspace { workspace, roster }, ProvisionBootstrap { plan, freshly_bound: Some(parent) }, Ok(21)),
    );
    let bootstrapped = provision_forward_action::<u64, u64, u64, u64, u64, u64, u64>(
        Observed::Bootstrapped(ProvisionWorkspace { workspace, roster }, Ok(31)),
    );
    assert(admit is Admit && foreign is RefuseCustody);
    assert(seeded matches Forward::ReadRoster(p, w) && (p, w) == (parent, workspace));
    assert(rostered matches Forward::BuildPlan(p, ProvisionWorkspace { workspace: w, roster: r }) && (p, w, r) == (parent, workspace, roster));
    assert(planned matches Forward::Bind(p, ProvisionWorkspace { workspace: w, roster: r }, q) && (p, w, r, q) == (parent, workspace, roster, plan));
    assert(managed matches Forward::IssueManaged(p, ProvisionWorkspace { workspace: w, roster: r }, ProvisionBootstrap { plan: q, freshly_bound: Some(bound) })
        && (p, w, r, q, bound) == (parent, workspace, roster, plan, parent));
    assert(supplied matches Forward::ReadProvided(p, ProvisionWorkspace { workspace: w, roster: r }, ProvisionBootstrap { plan: q, freshly_bound: None })
        && (p, w, r, q) == (parent, workspace, roster, plan));
    assert(credentialed matches Forward::Bootstrap(ProvisionWorkspace { workspace: w, roster: r }, ProvisionBootstrap { plan: q, freshly_bound: Some(bound) }, 21)
        && (w, r, q, bound) == (workspace, roster, plan, parent));
    assert(bootstrapped matches Forward::Finish(ProvisionWorkspace { workspace: w, roster: r }, 31) && (w, r) == (workspace, roster));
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
    let existing = provision_allocation_action::<u64, u64>(Observed::RuntimeBound(true));
    let unbound = provision_allocation_action::<u64, u64>(Observed::RuntimeBound(false));
    let qualified = provision_allocation_action::<u64, u64>(Observed::Placement(Ok(())));
    let needs_preview = provision_allocation_action::<u64, u64>(Observed::Journal(Ok(false), false));
    let retained_journal = provision_allocation_action::<u64, u64>(Observed::Journal(Ok(true), true));
    let fresh_journal = provision_allocation_action::<u64, u64>(Observed::Preview(Ok((reservation, true))));
    let saved = provision_allocation_action::<u64, u64>(Observed::JournalWrite(Some(reservation), ProvisionJournalWrite::Applied));
    assert(existing is ReuseBound && unbound is CheckPlacement && qualified is ReadJournal && needs_preview is Preview);
    assert(retained_journal matches Action::BeginJournal(None));
    assert(fresh_journal matches Action::BeginJournal(Some(original)) && original == reservation);
    assert(saved matches Action::BindJournaled(Some(original)) && original == reservation);
}

pub fn check_provision_home_send(plan: u64, acknowledgement: u64, error: u64) {
    let granted = provision_home_send::<u64, u64, u64>(plan, Ok(Some(ProvisionHomeGrant::First)));
    let observed = provision_home_send::<u64, u64, u64>(17, Ok(Some(ProvisionHomeGrant::Observe)));
    let read = provision_home_send::<u64, u64, u64>(plan, Ok(Some(ProvisionHomeGrant::Accepted(acknowledgement))));
    let uncertain = provision_home_send::<u64, u64, u64>(plan, Err(error));
    assert((granted matches ProvisionHomeSend::Finish(original) && original == plan) && (observed matches ProvisionHomeSend::Observe(17)) && (read matches ProvisionHomeSend::ReadAcknowledged(original, ack) && original == plan && ack == acknowledgement) && (uncertain matches ProvisionHomeSend::Refuse(actual) && actual == error)); // checks provision_home_send_result with provision_sandbox_client::check_provision_home_send in fenced_timeout::provision_sandbox::provision_home_send_requires_this_invocations_fresh_grant
    let replaced = provision_home_send::<u64, u64, u64>(plan, Ok(None));
    assert(replaced is CustodyLost);
}

pub fn check_provision_roster(capabilities: u64, revisions: u64) {
    use ProvisionRosterAction as Action;
    use ProvisionRosterObservation as Observation;
    let empty = provision_roster::<u64, u64>(Observation::Pins(0));
    let nonempty = provision_roster::<u64, u64>(Observation::Pins(1));
    let supported = provision_roster::<u64, u64>(Observation::Capabilities(capabilities, true));
    let unsupported = provision_roster::<u64, u64>(Observation::Capabilities(capabilities, false));
    let ready = provision_roster(Observation::Revisions(capabilities, revisions));
    let unavailable = provision_roster::<u64, u64>(Observation::Unavailable);
    let invalid = provision_roster::<u64, u64>(Observation::Invalid);
    assert(empty is Empty && nonempty is ReadCapabilities && unsupported is Refuse && (supported matches Action::ReadRevisions(grant) && grant == capabilities) && (ready matches Action::Ready(grant, roster) && (grant, roster) == (capabilities, revisions)) && unavailable is Retry && invalid is Refuse); // checks provision_roster_result with provision_sandbox_client::check_provision_roster in fenced_timeout::provision_sandbox::provision_roster_reads_only_pins_and_preserves_returned_grants
}

pub fn check_provision_runtime_boot(generation: u64, binding: Option<&RuntimeBinding>) {
    let selected = provision_runtime_boot(binding, generation);
    let old = provision_runtime_boot(None, 7);
    let missing_boot = RuntimeBinding {
        boot_id: None,
        provision_generation: Some(7),
        runtime_id: "runtime".to_string(),
        runtime_version: "image".to_string(),
        bound_at: "observation".to_string(),
    };
    let missing = provision_runtime_boot(Some(&missing_boot), 7);
    assert((selected is Some ==> (binding matches Some(original) && original.provision_generation == Some(generation))) && old is None && missing is None); // checks provision_runtime_boot_result with provision_sandbox_client::check_provision_runtime_boot in fenced_timeout::provision_sandbox::provision_boot_keeps_the_original_generation_and_identity
    assert((binding matches Some(runtime) && runtime.provision_generation == Some(generation) && runtime.boot_id is Some && cma_sandbox_domain::runtime_binding::runtime_boot_id_shape_rule(runtime, runtime.boot_id is Some)) ==> selected is Some);
    assert(selected matches Some(boot) ==> (binding matches Some(runtime) && (runtime.boot_id matches Some(original) && original@ == boot@)));
}

pub fn check_provision_home_ack(
    current: ProvisionHomeReceipt<'_>,
    acknowledged: ProvisionHomeReceipt<'_>,
) {
    let nothing_observed = provision_home_ack_requires_verify(None, acknowledged, true);
    let read_same_receipt = provision_home_ack_requires_verify(Some(acknowledged), acknowledged, true);
    let changed_authority = provision_home_ack_requires_verify(Some(acknowledged), acknowledged, false);
    let observed = provision_home_ack_requires_verify(Some(current), acknowledged, true);
    assert(nothing_observed && !read_same_receipt && changed_authority && (current.storage_generation@ != acknowledged.storage_generation@ ==> observed)); // checks provision_home_ack_result with provision_sandbox_client::check_provision_home_ack in fenced_timeout::provision_sandbox::provision_home_ack_verifies_absence_and_any_changed_coordinate
}

pub fn check_provision_bootstrap_receipt(
    plan: ProvisionBootstrapPlan<'_>,
    returned: ProvisionBootstrapReadback<'_>,
) {
    let result = provision_bootstrap_receipt(plan, returned);
    assert(returned.fence != plan.fence ==> result == Err(ProvisionBootstrapRefusal::Wire)); // checks provision_bootstrap_receipt_result with provision_sandbox_client::check_provision_bootstrap_receipt in fenced_timeout::provision_sandbox::provision_bootstrap_receipt_prioritizes_wire_evidence_over_the_snapshot_pin
    assert(result is Ok ==> returned.operation@ == plan.operation@ && returned.workspace.path@ == plan.path@ && returned.commands@.len() == plan.command_count);
    assert(result == Err(ProvisionBootstrapRefusal::Startup) ==> returned.fence == plan.fence && returned.commands@.len() == plan.command_count);
    let ghost wire = cma_operation_runner::fenced_timeout::provision_sandbox_rules::provision_bootstrap_wire(plan, returned);
    let ghost pin = cma_operation_runner::fenced_timeout::provision_sandbox_rules::provision_bootstrap_pin(plan, returned);
    assert(wire && pin ==> result is Ok);
    assert(wire && !pin ==> result == Err(ProvisionBootstrapRefusal::Startup));
    assert(!wire && !pin ==> result == Err(ProvisionBootstrapRefusal::Wire));
}

pub fn check_provision_bootstrap_request_action(target: u64, boot: &str, error: u64) {
    use ProvisionBootstrapRequestAction as Action;
    use ProvisionBootstrapRequestObservation as Observation;

    let missing = provision_bootstrap_request_action::<u64, u64>(Observation::Boot(None));
    let target_error = provision_bootstrap_request_action::<u64, u64>(Observation::Home(boot, Err(error)));
    let execution = Some((42, 99, 13));
    let mismatch = provision_bootstrap_request_action::<u64, u64>(Observation::Execution { target, boot, admitted: execution, planned_depth: 14 });
    let accepted = provision_bootstrap_request_action::<u64, u64>(Observation::Execution { target, boot, admitted: execution, planned_depth: 13 });
    assert(missing is InvalidAuthority && (target_error matches Action::Refuse(original) && original == error) && mismatch is InvalidAuthority && (accepted matches Action::Build(original, original_boot, 42, 99) && original == target && original_boot@ == boot@)); // checks provision_bootstrap_request_action_result with provision_sandbox_client::check_provision_bootstrap_request_action in fenced_timeout::provision_sandbox::provision_bootstrap_request_keeps_home_refusal_and_admitted_execution
    let authority = ProvisionBootstrapAuthority {
        status: SandboxStatus::Provisioning, parent_sandbox: boot, claimed_sandbox: boot,
        sandbox_resource: true, kind: MajorOpKind::ProvisionSandbox, phase: OpExecPhase::Executing,
        operation_id: "operation", origin_fence: 3, write_fence: 4, credential_generation: Some(1),
    };
    proof { reveal_strlit("operation"); }
    let entry = provision_bootstrap_request_action::<u64, u64>(Observation::Entry(authority));
    let have_boot = provision_bootstrap_request_action::<u64, u64>(Observation::Boot(Some(boot)));
    let have_home = provision_bootstrap_request_action::<u64, u64>(Observation::Home(boot, Ok(target)));
    assert(entry is ReadBoot);
    assert(have_boot matches Action::ReadHome(original) && original@ == boot@);
    assert(have_home matches Action::ReadExecution(original, original_boot) && original == target && original_boot@ == boot@);
}

pub fn check_provision_rollback_home(request: u64) {
    let detached = provision_rollback_home(true, true, Some(ProvisionRollbackHome {
        request, released: false, native_claim: false, receipt: false,
    }));
    let original = provision_rollback_home(false, true, Some(ProvisionRollbackHome {
        request, released: false, native_claim: false, receipt: false,
    }));
    let already_bound = provision_rollback_home(false, true, Some(ProvisionRollbackHome {
        request, released: false, native_claim: false, receipt: true,
    }));
    assert(detached is None && original == Some(request) && already_bound is None); // checks provision_rollback_home_result with provision_sandbox_client::check_provision_rollback_home in fenced_timeout::provision_sandbox::provision_rollback_reads_only_the_original_unresolved_home
}

pub fn check_provision_progress_write() {
    use ProvisionProgressWrite as Write;
    use ProvisionProgressAction as Action;
    let applied = provision_progress_write(Write::Applied);
    let stale = provision_progress_write(Write::StaleFence);
    let no_match = provision_progress_write(Write::Superseded);
    let lost_reply = provision_progress_write(Write::Unavailable);
    assert(applied is Continue && stale is LoseCustody && no_match is Retry && lost_reply == Action::Retry); // checks provision_progress_write_result with provision_sandbox_client::check_provision_progress_write in fenced_timeout::provision_sandbox::provision_progress_preserves_ownership_and_never_regresses_time
}

pub fn check_provision_progress_timestamp(retained: &str, sampled: &str) {
    let output = provision_progress_timestamp(retained, sampled);
    let tie = provision_progress_timestamp(retained, retained);
    assert(tie@ == retained@ && (!cma_operation_runner::writer::lexically_before(sampled.spec_bytes(), retained.spec_bytes()) ==> output@ == sampled@)); // checks provision_progress_timestamp_result with provision_sandbox_client::check_provision_progress_timestamp in fenced_timeout::provision_sandbox::provision_progress_preserves_ownership_and_never_regresses_time
    assert(cma_operation_runner::writer::lexically_before(sampled.spec_bytes(), retained.spec_bytes()) ==> output@ == retained@);
}

pub fn check_provision_credential(actual: &str, expected: &str) {
    use ProvisionCredentialAction as Action;
    use ProvisionCredentialObservation as Observation;
    let bad_expiry = provision_credential(Observation::Expiry(None, 5));
    let supplied = provision_credential(Observation::Connection(true, false));
    let invalid = provision_credential(Observation::Grant { expires: 35, now: 5, margin: 30, actual, expected: None });
    let bound = provision_credential(Observation::Grant { expires: 35, now: 5, margin: 30, actual, expected: Some(expected) });
    assert(bad_expiry is Refuse && supplied == Action::Ready && invalid is Refuse && (actual@ == expected@ ==> bound is Expiring) && (actual@ != expected@ ==> bound is Refuse)); // checks provision_credential_result with provision_sandbox_client::check_provision_credential in fenced_timeout::provision_sandbox::provision_credential_keeps_grant_and_inclusive_expiry_refusals
    let held = provision_credential(Observation::Material { sandbox: (actual, actual), owner: (expected, expected), same_source: true, generation: 1 });
    let source = provision_credential(Observation::Source(true));
    let managed = provision_credential(Observation::Connection(true, true));
    let expiry = provision_credential(Observation::Expiry(Some(36), 5));
    let valid = provision_credential(Observation::Grant { expires: 36, now: 5, margin: 30, actual, expected: Some(expected) });
    assert(held is ValidateSource && source is ValidateConnection && managed is ReadExpiry);
    assert(expiry matches Action::ReadGrant { expires: 36, now: 5 });
    assert(actual@ == expected@ ==> valid is Ready);
}

pub fn check_provision_home_capture(error: u64, rows: u64) {
    use ProvisionHomeCaptureAction as Action;
    use ProvisionHomeCaptureObservation as Observation;
    let from_expiry = provision_home_capture::<u64, u64, u64, u64>(Observation::Expired(Ok(false)));
    let absent = provision_home_capture::<u64, u64, u64, u64>(Observation::Inventory(Ok((ProvisionHomeReadback::Missing, rows))));
    let selected = provision_home_capture::<u64, u64, u64, u64>(Observation::Inventory(Ok((ProvisionHomeReadback::Validate(6), rows))));
    let refused = provision_home_capture::<u64, u64, u64, u64>(Observation::Receipt(Err(error)));
    assert(from_expiry is Pending && absent is ConfirmExpiry && (selected matches Action::Validate(6, original) && original == rows) && (refused matches Action::Refuse(original) && original == error)); // checks provision_home_capture_result with provision_sandbox_client::check_provision_home_capture in fenced_timeout::provision_sandbox::provision_home_capture_reads_expiry_only_after_absence
}

pub fn check_provision_warm_pool_entry(pool: u64) {
    use ProvisionWarmPoolAction as Action;
    let no_pool = provision_warm_pool_entry::<u64>(ProvisionWarmPoolEntry { pool: None, canary: false, attempt: 4, write_fence: 4, origin_fence: 1 });
    let canary = provision_warm_pool_entry(ProvisionWarmPoolEntry { pool: Some(pool), canary: true, attempt: 2, write_fence: 4, origin_fence: 1 });
    let first = provision_warm_pool_entry(ProvisionWarmPoolEntry { pool: Some(pool), canary: false, attempt: 1, write_fence: 7, origin_fence: 7 });
    let takeover = provision_warm_pool_entry(ProvisionWarmPoolEntry { pool: Some(pool), canary: false, attempt: 1, write_fence: 8, origin_fence: 7 });
    let retry = provision_warm_pool_entry(ProvisionWarmPoolEntry { pool: Some(pool), canary: false, attempt: 2, write_fence: 7, origin_fence: 7 });
    assert(no_pool is OrdinaryHome && canary is OrdinaryHome && (first matches Action::Fresh(original) && original == pool) && (takeover matches Action::ReadOriginal(original) && original == pool) && (retry matches Action::ReadOriginal(original) && original == pool)); // checks provision_warm_pool_entry_result with provision_sandbox_client::check_provision_warm_pool_entry in fenced_timeout::provision_sandbox::provision_pool_replays_after_retry_or_takeover_and_skips_canary
}

pub fn check_provision_execution_entry(original: u64, configured: u64) {
    use ProvisionExecutionAction as Action;
    let keep = provision_execution_entry(Some(original), configured, false);
    let pin_first = provision_execution_entry(None, configured, false);
    let pin_existing = provision_execution_entry(None, configured, true);
    assert((keep matches Action::Keep(value) && value == original) && (pin_first matches Action::Pin(value, save) && value == configured && !save) && (pin_existing matches Action::Pin(value, save) && value == configured && save)); // checks provision_execution_entry_result with provision_sandbox_client::check_provision_execution_entry in fenced_timeout::provision_sandbox::provision_pins_execution_without_overwriting_the_original
}

pub fn check_provision_home_prepare(original: u64, provider: u64, plan: u64, error: u64) {
    use ProvisionHomePrepareAction as Action;
    use ProvisionHomePrepareObservation as Observation;
    let missing = provision_home_prepare::<u64, u64, u64, u64>(Observation::Home(None));
    let preflight = provision_home_prepare::<u64, u64, u64, u64>(Observation::Plan(original, provider, Ok(plan)));
    let refused = provision_home_prepare(Observation::BeforeGrant(original, provider, plan, Err(error)));
    let ready = provision_home_prepare::<u64, u64, u64, u64>(Observation::BeforeGrant(original, provider, plan, Ok(())));
    assert(missing is MissingHomeOrStorage && (preflight matches Action::RecheckPlacement(home, storage, planned) && (home, storage, planned) == (original, provider, plan)) && (refused matches Action::Refuse(actual) && actual == error) && (ready matches Action::RequestGrant(home, storage, planned) && (home, storage, planned) == (original, provider, plan))); // checks provision_home_prepare_result with provision_sandbox_client::check_provision_home_prepare in fenced_timeout::provision_sandbox::provision_home_preflight_checks_placement_again_before_requesting_grant
}

pub fn check_provision_warm_pool_selection(pool: &str, release: u64, home: u64, error: u64) {
    use ProvisionWarmPoolObservation as Observation;
    use ProvisionWarmPoolSelection as Selection;
    let guarded = provision_warm_pool_selection::<u64, u64, u64>(Observation::Select(Some(pool), true, Some(release)));
    let fresh = provision_warm_pool_selection::<u64, u64, u64>(Observation::Select(None, true, Some(release)));
    let adopted = provision_warm_pool_selection::<u64, u64, u64>(Observation::Adopt(Ok(Some(home))));
    let unadopted = provision_warm_pool_selection::<u64, u64, u64>(Observation::Adopt(Ok(None)));
    let open = provision_warm_pool_selection::<u64, u64, u64>(Observation::OpenClaim(Ok(true)));
    let absent_claim = provision_warm_pool_selection::<u64, u64, u64>(Observation::OpenClaim(Ok(false)));
    let changed_release = provision_warm_pool_selection::<u64, u64, u64>(Observation::ReleaseCurrent(false));
    let read = provision_warm_pool_selection::<u64, u64, u64>(Observation::OpenClaim(Err(error)));
    assert((guarded matches Selection::Guarded(original) && original@ == pool@) && (fresh matches Selection::CheckRelease(original) && original == release) && (adopted matches Selection::Save(original) && original == home) && unadopted is ReadOpenClaim && open is Retry && absent_claim is OrdinaryHome && changed_release is RefreshRelease && (read matches Selection::Refuse(original) && original == error)); // checks provision_warm_pool_selection_result with provision_sandbox_client::check_provision_warm_pool_selection in fenced_timeout::provision_sandbox::provision_open_claim_prevents_fallback_to_ordinary_home
}

pub fn check_provision_bootstrap_parent(parent: u64, error: u64) {
    use ProvisionBootstrapParentAction as Action;
    use ProvisionBootstrapParentObservation as Observation;
    let fresh = provision_bootstrap_parent::<u64, u64>(Observation::Entry(MajorOpKind::ProvisionSandbox, OpExecPhase::Executing, Some(parent)));
    let read = provision_bootstrap_parent::<u64, u64>(Observation::Entry(MajorOpKind::ProvisionSandbox, OpExecPhase::Executing, None));
    let current = provision_bootstrap_parent::<u64, u64>(Observation::Read(Ok(Some(parent))));
    let missing = provision_bootstrap_parent::<u64, u64>(Observation::Read(Ok(None)));
    let refused = provision_bootstrap_parent::<u64, u64>(Observation::Read(Err(error)));
    assert((fresh matches Action::ReadRuntime(original, from_bind) && original == parent && from_bind) && read is ReadParent && (current matches Action::ReadRuntime(original, from_bind) && original == parent && !from_bind) && missing is LoseCustody && (refused matches Action::Refuse(original) && original == error)); // checks provision_bootstrap_parent_result with provision_sandbox_client::check_provision_bootstrap_parent in fenced_timeout::provision_sandbox::provision_bootstrap_reads_parent_only_without_a_fresh_binding
    let foreign = provision_bootstrap_parent::<u64, u64>(Observation::Entry(MajorOpKind::ClaimPreparedSandbox, OpExecPhase::Executing, Some(parent)));
    let rollback = provision_bootstrap_parent::<u64, u64>(Observation::Entry(MajorOpKind::ProvisionSandbox, OpExecPhase::FencingRollback, Some(parent)));
    let waiting = provision_bootstrap_parent::<u64, u64>(Observation::Runtime(parent, false, false));
    let bound = provision_bootstrap_parent::<u64, u64>(Observation::Runtime(parent, true, true));
    let adopted = provision_bootstrap_parent::<u64, u64>(Observation::Runtime(parent, false, true));
    assert(foreign is LoseCustody && rollback is LoseCustody && waiting is RuntimeMissing);
    assert((bound matches Action::Run(original, fresh) && original == parent && fresh) && (adopted matches Action::Run(original, fresh) && original == parent && !fresh));
}

pub fn check_provision_bootstrap_send(binding: &RuntimeBinding, handle: u64, store_error: u64, provider_error: u32, response: u64) {
    use ProvisionBootstrapSendAction as Action;
    use ProvisionBootstrapSendObservation as Observation;
    let lost = provision_bootstrap_send::<u64, u64, u64, u32>(Observation::Reply(Ok(None)));
    let unavailable = provision_bootstrap_send::<u64, u64, u64, u32>(Observation::Reply(Err(store_error)));
    let refused = provision_bootstrap_send::<u64, u64, u64, u32>(Observation::Reply(Ok(Some(Err(provider_error)))));
    let received = provision_bootstrap_send::<u64, u64, u64, u32>(Observation::Reply(Ok(Some(Ok(response)))));
    let completed = provision_bootstrap_send::<u64, u64, u64, u32>(Observation::Receipt(response, Ok(())));
    assert(lost is ReceiverMissing && (unavailable matches Action::ReceiverError(original) && original == store_error) && (refused matches Action::SendRefused(original) && original == provider_error) && (received matches Action::ValidateReceipt(original) && original == response) && (completed matches Action::Complete(original) && original == response)); // checks provision_bootstrap_send_result with provision_sandbox_client::check_provision_bootstrap_send in fenced_timeout::provision_sandbox::provision_bootstrap_send_carries_typed_receiver_fault_and_validated_reply
    let fresh = provision_bootstrap_send::<u64, u64, u64, u32>(Observation::Binding(true, Some(binding)));
    let retained = provision_bootstrap_send::<u64, u64, u64, u32>(Observation::Binding(false, Some(binding)));
    let missing = provision_bootstrap_send::<u64, u64, u64, u32>(Observation::Binding(true, None));
    let adopted = provision_bootstrap_send::<u64, u64, u64, u32>(Observation::Handle(Ok(handle)));
    let failed_adoption = provision_bootstrap_send::<u64, u64, u64, u32>(Observation::Handle(Err(provider_error)));
    let bad_receipt = provision_bootstrap_send::<u64, u64, u64, u32>(Observation::Receipt(response, Err(provider_error)));
    assert((fresh matches Action::Fresh(original) && original@ == binding.runtime_id@) && retained is Adopt && missing is BindingMissing);
    assert(adopted matches Action::ConfirmReceiver(original) && original == handle);
    assert((failed_adoption matches Action::Refuse(original) && original == provider_error) && (bad_receipt matches Action::Refuse(original) && original == provider_error));
}

pub fn check_provision_issuance(issuer: u64, material: u64, error: u64) {
    use ProvisionIssuanceAction as Action;
    use ProvisionIssuanceObservation as Observation;
    let absent = provision_issuance::<u64, u64, u64, u32>(Observation::Issuer(None));
    let available = provision_issuance::<u64, u64, u64, u32>(Observation::Issuer(Some(issuer)));
    let issued = provision_issuance::<u64, u64, u64, u32>(Observation::Managed(Ok(material)));
    let refused = provision_issuance::<u64, u64, u64, u32>(Observation::Managed(Err(error)));
    let unstaged = provision_issuance::<u64, u64, u64, u32>(Observation::Supplied(Ok(None)));
    let supplied = provision_issuance::<u64, u64, u64, u32>(Observation::Supplied(Ok(Some(material))));
    let unavailable = provision_issuance::<u64, u64, u64, u32>(Observation::Supplied(Err(42)));
    assert(absent is MissingIssuer && (available matches Action::Issue(original) && original == issuer) && (issued matches Action::Ready(original) && original == material) && (refused matches Action::Settle(original) && original == error) && unstaged is Retry && (supplied matches Action::Ready(original) && original == material) && unavailable is Retry); // checks provision_issuance_result with provision_sandbox_client::check_provision_issuance in fenced_timeout::provision_sandbox::provision_keeps_issued_material_or_settles_its_original_error
}

pub fn check_provision_issuance_refusal(original: u64, store: u32) {
    use ProvisionIssuanceFailure as Observation;
    use ProvisionIssuanceRefusal as Action;
    let uncertain = provision_issuance_refusal::<u64, u64, u32>(Observation::Issuer(original, true));
    let known = provision_issuance_refusal::<u64, u64, u32>(Observation::Issuer(original, false));
    let applied = provision_issuance_refusal::<u64, u64, u32>(Observation::Ruling(original, Ok(Confirmed::Applied(21))));
    let replayed = provision_issuance_refusal::<u64, u64, u32>(Observation::Ruling(original, Ok(Confirmed::Replayed(21))));
    let unavailable = provision_issuance_refusal::<u64, u64, u32>(Observation::Ruling(original, Err(store)));
    let stale = provision_issuance_refusal::<u64, u64, u32>(Observation::Ruling(original, Ok(Confirmed::StaleFence)));
    let retryable = provision_issuance_refusal::<u64, u64, u32>(Observation::Classified(true));
    let fatal = provision_issuance_refusal::<u64, u64, u32>(Observation::Classified(false));
    assert((uncertain matches Action::ReadRuling(error) && error == original) && (known matches Action::Classify(error) && error == original) && applied is Fatal && replayed is Fatal && (unavailable matches Action::Classify(error) && error == original) && (stale matches Action::Classify(error) && error == original) && retryable is Retry && fatal is Fatal); // checks provision_issuance_refusal_result with provision_sandbox_client::check_provision_issuance_refusal in fenced_timeout::provision_sandbox::provision_issuer_refusal_only_honors_confirmed_rollback
}

}
