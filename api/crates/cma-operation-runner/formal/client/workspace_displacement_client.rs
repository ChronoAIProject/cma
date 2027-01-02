use cma_sandbox_domain::status::SandboxStatus;
use cma_operation_runner::workspace::displacement::*;
use vstd::prelude::*;

verus! {

pub fn check_workspace_stop_source() {
    let exact = WorkspaceObservedParent {
        revision: 7, same_runtime: true, same_home: true, same_status: true,
    };
    let retired = WorkspaceObservedParent { same_status: false, ..exact };
    let recorded = workspace_stop_source(7, true, Some(exact));
    let observed = workspace_stop_source(7, false, Some(exact));
    let changed = workspace_stop_source(8, true, Some(exact));
    let status_changed = workspace_stop_source(7, false, Some(retired));
    let absent = workspace_stop_source(7, false, None);
    assert(changed is Refuse); // checks workspace_stop_source_rule with workspace_displacement_client::check_workspace_stop_source in workspace_displacement::settlement_uses_a_stop_for_the_locked_parent
    assert(recorded is Recorded && observed is Observed && status_changed is Refuse && absent is Refuse);
}

pub fn check_workspace_displacement(
    pin: WorkspaceRuntimePin<'_>, successor: WorkspaceRuntimePin<'_>,
)
    requires !same_workspace_runtime_rule(pin, successor, true),
{
    let unproved = workspace_displacement(Some(pin), Some(successor), None);
    assert(unproved is WaitForStop);
    let proved = workspace_displacement(Some(pin), Some(successor), Some(pin));
    assert(proved is SettleInterrupted); // checks workspace_displacement_rule with workspace_displacement_client::check_workspace_displacement in workspace_displacement::displaced_create_uses_only_the_exact_old_runtime
    let foreign = workspace_displacement(Some(pin), Some(successor), Some(successor));
    assert(foreign is WaitForStop);
    let live = workspace_displacement(Some(pin), Some(pin), None);
    assert(live is Continue);
    let initial = workspace_displacement(None, None, None);
    assert(initial is Continue);
    let stopped = workspace_displacement(Some(pin), None, Some(pin));
    assert(stopped is SettleInterrupted);
    let still_recorded = workspace_displacement(Some(pin), Some(pin), Some(pin));
    assert(still_recorded is Continue);
}

pub proof fn workspace_displacement_has_one_answer(
    pinned: Option<WorkspaceRuntimePin<'_>>,
    current: Option<WorkspaceRuntimePin<'_>>,
    stopped: Option<WorkspaceRuntimePin<'_>>,
    left: WorkspaceDisplacement, right: WorkspaceDisplacement,
)
    requires
        workspace_displacement_rule(pinned, current, stopped, left),
        workspace_displacement_rule(pinned, current, stopped, right),
    ensures left == right,
{
    match left {
        WorkspaceDisplacement::Continue => assert(right is Continue),
        WorkspaceDisplacement::WaitForStop => assert(right is WaitForStop),
        WorkspaceDisplacement::SettleInterrupted => assert(right is SettleInterrupted),
    }
}

pub fn check_workspace_resume_stop() {
    let unread = resume_workspace_stop(true, true, true, false, None);
    let pinned = resume_workspace_stop(true, true, true, false, Some(true));
    let unpinned = resume_workspace_stop(true, true, true, false, Some(false));
    assert(unread is ObservePins && pinned is WaitForStop && unpinned is Admit); // checks workspace_resume_stop_rule with workspace_displacement_client::check_workspace_resume_stop in workspace_displacement::only_missing_stop_for_a_pinned_runtime_loss_resume_defers
    let recorded = resume_workspace_stop(true, true, true, true, None);
    let suspend = resume_workspace_stop(true, false, true, false, None);
    let ordinary = resume_workspace_stop(true, true, false, false, None);
    let rollback = resume_workspace_stop(false, true, true, false, None);
    assert(recorded is Admit && suspend is Admit && ordinary is Admit && rollback is Admit);
}

pub fn check_interruption_readback() {
    let receipt_only = interruption_readback(true, false);
    let aggregate_only = interruption_readback(false, true);
    let neither = interruption_readback(false, false);
    let exact = interruption_readback(true, true);
    assert(!receipt_only && !aggregate_only && !neither && exact); // checks interruption_readback_rule with workspace_displacement_client::check_interruption_readback in workspace_displacement::interruption_requires_the_exact_receipt_and_aggregate
}

pub fn check_workspace_stop_claim() {
    proof {
        reveal_strlit("workspace");
        reveal_strlit("owner");
        reveal_strlit("other");
    }
    let claim = WorkspaceStopClaim { workspace: "workspace", owner: "owner", originating_fence: 4 };
    let other = WorkspaceStopClaim { owner: "other", ..claim };
    let different_owner = workspace_stop_claim_matches(Some(claim), other, true);
    assert(!different_owner); // checks workspace_stop_claim_rule with workspace_displacement_client::check_workspace_stop_claim in workspace_displacement::stop_record_names_the_exact_workspace_claim
    let exact = workspace_stop_claim_matches(Some(claim), claim, true);
    let other_fence = workspace_stop_claim_matches(
        Some(claim), WorkspaceStopClaim { originating_fence: 5, ..claim }, true,
    );
    let changed_target = workspace_stop_claim_matches(Some(claim), claim, false);
    let no_claim = workspace_stop_claim_matches(None, claim, true);
    assert(exact && !other_fence && !changed_target && !no_claim);
}

pub fn check_workspace_recorded_pause(
    pin: WorkspaceRuntimePin<'_>, other: WorkspaceRuntimePin<'_>,
)
    requires !same_workspace_runtime_rule(pin, other, true),
{
    let claim = WorkspaceStopClaim { workspace: "workspace", owner: "owner", originating_fence: 4 };
    let exact = workspace_recorded_pause(Some(claim), claim, true, pin, pin, Some(pin));
    let other_stop = workspace_recorded_pause(Some(claim), claim, true, pin, pin, Some(other));
    assert(!other_stop); // checks workspace_recorded_pause_rule with workspace_displacement_client::check_workspace_recorded_pause in workspace_displacement::recorded_pause_matches_both_runtime_identities
    let other_outer = workspace_recorded_pause(Some(claim), claim, true, pin, other, Some(pin));
    let no_stop = workspace_recorded_pause(Some(claim), claim, true, pin, pin, None);
    let no_claim = workspace_recorded_pause(None, claim, true, pin, pin, Some(pin));
    assert(exact && !other_outer && !no_stop && !no_claim);
}

pub fn check_workspace_pause_stop(
    pin: WorkspaceRuntimePin<'_>, other_boot: &str,
)
    requires pin.boot_id@ != other_boot@,
{
    let changed = WorkspaceRuntimePin {
        sandbox_id: pin.sandbox_id,
        runtime_id: pin.runtime_id,
        generation: pin.generation,
        boot_id: other_boot,
        home_identity: pin.home_identity,
    };
    let exact = workspace_pause_stop(pin, pin);
    let foreign = workspace_pause_stop(pin, changed);
    assert(exact && !foreign); // checks workspace_pause_stop_rule with workspace_displacement_client::check_workspace_pause_stop in workspace_displacement::recorded_pause_requires_the_exact_pin
}

pub fn check_workspace_capture() {
    proof {
        reveal_strlit("operation");
        reveal_strlit("member");
        reveal_strlit("foreign");
        reveal_strlit("pod");
        reveal_strlit("request");
    }
    let pin = WorkspaceRuntimePin {
        sandbox_id: "parent", runtime_id: "runtime", generation: 4,
        boot_id: "boot", home_identity: "home",
    };
    let capture = WorkspaceCapturedPod {
        operation: "operation", runtime: pin, member_uid: "member", pod_uid: "pod",
        request_digest: "request",
    };
    let exact = workspace_capture_matches("operation", pin, "member", capture);
    let foreign = workspace_capture_matches("foreign", pin, "member", capture);
    let different_member = workspace_capture_matches("operation", pin, "foreign", capture);
    assert(!foreign); // checks workspace_capture_rule with workspace_displacement_client::check_workspace_capture in workspace_displacement::capture_names_the_original_operation_runtime_and_member
    assert(exact && !different_member);
}

pub fn check_native_workspace_pin() {
    let first_without_pod = native_workspace_pin(None, None, None);
    assert(first_without_pod is WaitForCapture); // checks native_workspace_pin_rule with workspace_displacement_client::check_native_workspace_pin in workspace_displacement::native_pin_waits_for_an_exact_pod
    let first = native_workspace_pin(None, None, Some(true));
    let backfill = native_workspace_pin(Some(true), None, Some(true));
    let reuse = native_workspace_pin(Some(true), Some(true), None);
    assert(first is SaveCapture && backfill is SaveCapture && reuse is ReuseCapture);
    let moved = native_workspace_pin(Some(false), None, Some(true));
    let conflicting = native_workspace_pin(Some(true), Some(false), Some(true));
    let orphan = native_workspace_pin(None, Some(true), Some(true));
    assert(moved is Refuse && conflicting is Refuse && orphan is Refuse);
    let moved_without_capture = native_workspace_pin(Some(false), None, None);
    assert(moved_without_capture is WaitForCapture);
}

pub fn check_workspace_runtime_loss_predecessor() {
    proof {
        reveal_strlit("member");
        reveal_strlit("request");
        reveal_strlit("other");
        reveal_strlit("version");
    }
    let pin = WorkspacePredecessorIdentity {
        member_uid: "member", generation: 4, home_identity: "home", request_sha256: "request",
    };
    let foreign = WorkspacePredecessorIdentity { request_sha256: "other", ..pin };
    let exact = workspace_runtime_loss_predecessor(pin, pin, "member", "version", "version");
    let different = workspace_runtime_loss_predecessor(pin, foreign, "member", "version", "version");
    let moved = workspace_runtime_loss_predecessor(pin, pin, "member", "version", "other");
    assert(exact && !different && !moved); // checks workspace_runtime_loss_predecessor_rule with workspace_displacement_client::check_workspace_runtime_loss_predecessor in workspace_displacement::runtime_loss_requires_the_original_request_and_resume_revision
}

pub fn check_workspace_replacement_stop() {
    proof {
        reveal_strlit("original");
        reveal_strlit("successor");
        reveal_strlit("member");
        reveal_strlit("foreign");
        reveal_strlit("version");
        reveal_strlit("pod"); reveal_strlit("old-pod");
    }
    let pin = WorkspaceRuntimePin {
        sandbox_id: "parent", runtime_id: "runtime", generation: 4, boot_id: "original", home_identity: "home",
    };
    let current = WorkspaceRuntimePin { generation: 5, boot_id: "successor", ..pin };
    let observed = WorkspaceReplacementObservation {
        member_uid: "member", provider_version: "version", pod_uid: "pod",
        generation: 5, boot_id: "successor", home_identity: "home",
    };
    let exact = workspace_replacement_stop(pin, current, "member", ("member", "old-pod"), observed);
    let foreign = workspace_replacement_stop(
        pin, current, "member", ("member", "old-pod"), WorkspaceReplacementObservation { member_uid: "foreign", ..observed },
    );
    let earlier_boot = workspace_replacement_stop(
        pin, current, "member", ("member", "old-pod"), WorkspaceReplacementObservation { boot_id: "original", ..observed },
    );
    let repeated_pod = workspace_replacement_stop(pin, current, "member", ("member", "pod"), observed);
    let wrong_predecessor = workspace_replacement_stop(pin, current, "member", ("foreign", "old-pod"), observed);
    assert(!repeated_pod && !wrong_predecessor);
    assert(exact && !foreign && !earlier_boot); // checks workspace_replacement_stop_rule with workspace_displacement_client::check_workspace_replacement_stop in workspace_displacement::replacement_stop_matches_the_live_successor
}

pub fn check_workspace_pinned_stops() {
    let pause = WorkspacePinnedStop { recorded_pause: true, recorded_runtime_loss: false };
    let loss = WorkspacePinnedStop { recorded_pause: false, recorded_runtime_loss: true };
    let missing = WorkspacePinnedStop { recorded_pause: false, recorded_runtime_loss: false };
    let covered = [pause, loss];
    let uncovered_first = [missing, loss];
    let uncovered_last = [pause, missing];
    let complete = workspace_pinned_stops(&covered);
    let first_missing = workspace_pinned_stops(&uncovered_first);
    let last_missing = workspace_pinned_stops(&uncovered_last);
    proof {
        assert forall|i: int| 0 <= i < covered@.len()
            implies #[trigger] pinned_stop_covered(covered@[i]) by {
            assert(i == 0 || i == 1);
        }
        assert(!pinned_stop_covered(uncovered_first@[0]));
        assert(!pinned_stop_covered(uncovered_last@[1]));
    }
    assert(complete && !first_missing && !last_missing); // checks workspace_pinned_stops_rule with workspace_displacement_client::check_workspace_pinned_stops in workspace_displacement::resume_requires_every_pinned_workspace_stop
    let empty = workspace_pinned_stops(&[]);
    assert(empty);
}

pub fn check_workspace_pinned_capture() {
    proof {
        reveal_strlit("member");
        reveal_strlit("old");
        reveal_strlit("other");
        reveal_strlit("request");
    }
    let pause = WorkspacePinnedCapture { recorded_pause: true, capture: None };
    let missing = WorkspacePinnedCapture { recorded_pause: false, capture: None };
    let old = WorkspacePinnedCapture { recorded_pause: false, capture: Some(("member", "old", "request")) };
    let other = WorkspacePinnedCapture { recorded_pause: false, capture: Some(("member", "other", "request")) };
    let uncaptured = workspace_pinned_capture(&[pause, missing]);
    let conflicting = workspace_pinned_capture(&[old, other]);
    proof {
        reveal_with_fuel(predecessor_capture_prefix, 3);
    }
    assert(uncaptured == WorkspacePredecessorCapture::Unconfirmed(1) && conflicting is Conflict); // checks workspace_pinned_capture_rule with workspace_displacement_client::check_workspace_pinned_capture in workspace_displacement::resume_observes_every_unstopped_capture
    let exact = workspace_pinned_capture(&[pause, old, old]);
    let only_pause = workspace_pinned_capture(&[pause]);
    let missing_after_capture = workspace_pinned_capture(&[old, missing]);
    proof {
        reveal_with_fuel(predecessor_capture_prefix, 4);
    }
    assert(exact == WorkspacePredecessorCapture::Use(1) && only_pause is Absent);
    assert(missing_after_capture == WorkspacePredecessorCapture::Unconfirmed(1));
}

pub fn check_workspace_transition_path() {
    proof {
        reveal_strlit("member");
        reveal_strlit("another");
        reveal_strlit("version");
    }
    let stopped = Some(("member", "version"));
    let foreign = Some(("another", "version"));
    let replay = workspace_transition_path(true, true, None, None, true, None);
    let first = workspace_transition_path(false, true, None, None, true, None);
    let rejected = workspace_transition_path(false, true, stopped, foreign, true, Some(true));
    let observe = workspace_transition_path(false, true, stopped, stopped, true, None);
    let reserve = workspace_transition_path(false, true, stopped, stopped, true, Some(false));
    let proven = workspace_transition_path(false, true, stopped, stopped, true, Some(true));
    assert(replay is Replay); // checks workspace_transition_path_rule with workspace_displacement_client::check_workspace_transition_path in workspace_displacement::resume_permit_preserves_replay_and_exact_observation_order
    assert(first is ReadStopped && rejected is Refuse && observe is ObserveStop);
    assert(reserve is Reserve && proven is ReserveWithStop);
}

pub fn check_workspace_displacement_claim() {
    proof { reveal_strlit("executing"); reveal_strlit("fencing"); }
    let claim = WorkspaceDisplacementClaim {
        stored_claim: WorkspaceStopClaim { workspace: "workspace", owner: "owner", originating_fence: 3 },
        owner_member: "numbered", ordinary_holder: "ordinary", ordinary_fence: 6,
        operation: "initialize", phase: "executing", fence: 4, deadline: 200, revision: 9,
    };
    let exact = workspace_displacement_claim(claim, Some(claim), false, false);
    let cleanup = workspace_displacement_claim(claim, Some(claim), true, false);
    let owned_cleanup = workspace_displacement_claim(claim, Some(claim), false, true);
    assert(exact && !cleanup && !owned_cleanup); // checks workspace_displacement_claim_rule with workspace_displacement_client::check_workspace_displacement_claim in workspace_displacement::displacement_claim_binds_ordinary_and_numbered_work
    let phase = workspace_displacement_claim(claim, Some(WorkspaceDisplacementClaim { phase: "fencing", ..claim }), false, false);
    let ordinary_fence = workspace_displacement_claim(claim, Some(WorkspaceDisplacementClaim { ordinary_fence: 7, ..claim }), false, false);
    let deadline = workspace_displacement_claim(claim, Some(WorkspaceDisplacementClaim { deadline: 201, ..claim }), false, false);
    assert(!phase && !ordinary_fence && !deadline);
}

pub fn check_workspace_runtime_loss_source() {
    proof {
        reveal_strlit("member"); reveal_strlit("version"); reveal_strlit("old-image");
        reveal_strlit("foreign"); reveal_strlit("boot"); reveal_strlit("request");
    }
    let stopped = WorkspacePredecessorIdentity {
        member_uid: "member", generation: 4, home_identity: "home", request_sha256: "request",
    };
    let source = WorkspaceRuntimeLossSource {
        binding_generation: Some(4), binding_image: "old-image", home_identity: "home",
        boot_id: "boot", stopped_image: "old-image", permit_member: "member",
    };
    let foreign = WorkspaceRuntimeLossSource { permit_member: "foreign", ..source };
    let exact = workspace_runtime_loss_source(true, source, stopped, stopped, "member", "version", "version");
    let changed_permit = workspace_runtime_loss_source(true, foreign, stopped, stopped, "member", "version", "version");
    assert(exact && !changed_permit); // checks workspace_runtime_loss_source_rule with workspace_displacement_client::check_workspace_runtime_loss_source in workspace_displacement::runtime_loss_admission_names_the_original_binding
    let unrelated = workspace_runtime_loss_source(false, source, stopped, stopped, "member", "version", "version");
    let different_image = workspace_runtime_loss_source(true, WorkspaceRuntimeLossSource { stopped_image: "foreign", ..source }, stopped, stopped, "member", "version", "version");
    assert(!unrelated && !different_image);
}

pub fn check_workspace_interruption_write() {
    let before_stop = workspace_interruption_write(true, None);
    let settled = workspace_interruption_write(true, Some(WorkspaceDisplacement::SettleInterrupted));
    let waiting = workspace_interruption_write(true, Some(WorkspaceDisplacement::WaitForStop));
    let stale = workspace_interruption_write(false, Some(WorkspaceDisplacement::SettleInterrupted));
    assert(before_stop is CheckStop && settled is Publish && waiting is Refuse && stale is Refuse); // checks workspace_interruption_write_rule with workspace_displacement_client::check_workspace_interruption_write in workspace_displacement::locked_claim_and_stop_are_both_required_for_interruption
}

pub fn check_workspace_pin_candidate() {
    proof { reveal_strlit("another"); reveal_strlit("preparing"); reveal_strlit("create_workspace"); }
    let pinned = WorkspaceRuntimePin {
        sandbox_id: "parent", runtime_id: "runtime", generation: 4, boot_id: "boot", home_identity: "home",
    };
    let candidate = WorkspacePinCandidate {
        sandbox: "parent", record_sandbox: "parent", owner: "owner", record_owner: "owner",
        status: "preparing", kind: "create_workspace", operation: "op", target_operation: "op",
        has_originating_fence: true, runtime: pinned,
    };
    let exact = workspace_pin_candidate(candidate, pinned, "owner");
    let wrong_operation = workspace_pin_candidate(WorkspacePinCandidate { operation: "another", ..candidate }, pinned, "owner");
    assert(exact && !wrong_operation); // checks workspace_pin_candidate_rule with workspace_displacement_client::check_workspace_pin_candidate in workspace_displacement::only_exact_workspace_initializations_enter_the_stop_scan
    let wrong_owner = workspace_pin_candidate(WorkspacePinCandidate { record_owner: "another", ..candidate }, pinned, "owner");
    let wrong_boot = workspace_pin_candidate(WorkspacePinCandidate { runtime: WorkspaceRuntimePin { boot_id: "another", ..pinned }, ..candidate }, pinned, "owner");
    assert(!wrong_owner && !wrong_boot);
}

pub fn check_workspace_historical_pause() {
    proof { reveal_strlit("home"); reveal_strlit("foreign"); }
    let pin = WorkspaceRuntimePin {
        sandbox_id: "parent", runtime_id: "runtime", generation: 4, boot_id: "boot", home_identity: "home",
    };
    let exact = workspace_historical_pause(pin, pin, "home", true, true);
    let wrong_home = workspace_historical_pause(pin, pin, "foreign", true, true);
    let wrong_order = workspace_historical_pause(pin, pin, "home", true, false);
    assert(exact && !wrong_home && !wrong_order); // checks workspace_historical_pause_rule with workspace_displacement_client::check_workspace_historical_pause in workspace_displacement::historical_pause_requires_the_exact_predecessor_and_home
    let wrong_lease = workspace_historical_pause(pin, pin, "home", false, true);
    assert(!wrong_lease);
}

pub fn check_workspace_recorded_runtime_loss() {
    proof { reveal_strlit("pod"); reveal_strlit("other"); }
    let runtime = WorkspaceRuntimePin {
        sandbox_id: "parent", runtime_id: "runtime", generation: 4, boot_id: "boot", home_identity: "home",
    };
    let capture = WorkspaceCapturedPod {
        operation: "op", runtime, member_uid: "member", pod_uid: "pod", request_digest: "request",
    };
    let claim = WorkspaceStopClaim { workspace: "workspace", owner: "owner", originating_fence: 3 };
    let exact = workspace_recorded_runtime_loss(Some(claim), claim, true, true, capture, Some(capture));
    let divergent = workspace_recorded_runtime_loss(Some(claim), claim, true, true, capture, Some(WorkspaceCapturedPod { pod_uid: "other", ..capture }));
    let wrong_receipt = workspace_recorded_runtime_loss(Some(claim), claim, true, false, capture, Some(capture));
    assert(exact && !divergent && !wrong_receipt); // checks workspace_recorded_runtime_loss_rule with workspace_displacement_client::check_workspace_recorded_runtime_loss in workspace_displacement::runtime_loss_replay_requires_the_exact_workspace_and_pod
    let absent = workspace_recorded_runtime_loss(Some(claim), claim, true, true, capture, None);
    assert(!absent);
}


pub fn check_workspace_replacement_match() {
    proof {
        reveal_strlit("old"); reveal_strlit("new"); reveal_strlit("member");
        reveal_strlit("v"); reveal_strlit("p"); reveal_strlit("q");
    }
    let pin = WorkspaceRuntimePin { sandbox_id: "s", runtime_id: "r", generation: 4, boot_id: "old", home_identity: "h" };
    let binding = WorkspaceSuccessorBinding { runtime_id: "r", generation: Some(5), boot_id: Some("new") };
    let parent = WorkspaceSuccessor {
        status: SandboxStatus::Active, sandbox_id: "s", binding: Some(binding),
        native_member: Some("member"), home_identity: Some("h"),
    };
    let evidence = WorkspaceReplacementObservation {
        member_uid: "member", provider_version: "v", pod_uid: "q", generation: 5, boot_id: "new", home_identity: "h",
    };
    let predecessor = ("member", "p");
    let exact = workspace_replacement_match(pin, parent, predecessor, evidence);
    let identity = workspace_replacement_match(pin, WorkspaceSuccessor { home_identity: None, ..parent }, predecessor, evidence);
    let inactive = workspace_replacement_match(pin, WorkspaceSuccessor { status: SandboxStatus::Paused, ..parent }, predecessor, evidence);
    let unbound = workspace_replacement_match(pin, WorkspaceSuccessor { binding: None, ..parent }, predecessor, evidence);
    let no_boot = workspace_replacement_match(pin, WorkspaceSuccessor { binding: Some(WorkspaceSuccessorBinding { boot_id: None, ..binding }), ..parent }, predecessor, evidence);
    let no_generation = workspace_replacement_match(pin, WorkspaceSuccessor { binding: Some(WorkspaceSuccessorBinding { generation: None, ..binding }), ..parent }, predecessor, evidence);
    let no_home = workspace_replacement_match(pin, WorkspaceSuccessor { native_member: None, ..parent }, predecessor, evidence);
    let foreign = workspace_replacement_match(pin, parent, predecessor, WorkspaceReplacementObservation { boot_id: "old", ..evidence });
    let ghost all = exact is Matched && identity is ReadIdentity && inactive is Refuse && unbound is Refuse
        && no_boot is Refuse && no_generation is Refuse && no_home is Refuse && foreign is Refuse;
    assert(all); // checks workspace_replacement_match_rule with workspace_displacement_client::check_workspace_replacement_match in workspace_displacement::replacement_verification_requires_active_binding_and_the_exact_provider
}

pub fn check_workspace_replacement_probe() {
    proof { reveal_strlit("old"); reveal_strlit("new"); reveal_strlit("h"); reveal_strlit("x"); }
    let pin = WorkspaceRuntimePin { sandbox_id: "s", runtime_id: "r", generation: 4, boot_id: "old", home_identity: "h" };
    let binding = WorkspaceSuccessorBinding { runtime_id: "r", generation: Some(5), boot_id: Some("new") };
    let parent = WorkspaceSuccessor {
        status: SandboxStatus::Active, sandbox_id: "s", binding: Some(binding),
        native_member: Some("member"), home_identity: None,
    };
    let literal = Some((pin, true));
    let provider_missing = workspace_replacement_probe(false, parent, None);
    let target = workspace_replacement_probe(true, parent, None);
    let no_pod = workspace_replacement_probe(true, parent, Some((pin, false)));
    let home = workspace_replacement_probe(true, parent, literal);
    let eligible = WorkspaceSuccessor { home_identity: Some("h"), ..parent };
    let query = workspace_replacement_probe(true, eligible, literal);
    let same = workspace_replacement_probe(true, WorkspaceSuccessor { binding: Some(WorkspaceSuccessorBinding { generation: Some(4), ..binding }), ..eligible }, literal);
    let other_home = workspace_replacement_probe(true, WorkspaceSuccessor { home_identity: Some("x"), ..parent }, literal);
    let ghost all = provider_missing is NoStop && target is ReadTarget && no_pod is NoStop && home is ReadIdentity
        && query == WorkspaceReplacementProbe::Query("new") && same is NoStop && other_home is NoStop;
    assert(all); // checks workspace_replacement_probe_rule with workspace_displacement_client::check_workspace_replacement_probe in workspace_displacement::provider_is_queried_only_for_the_current_successor
}


pub fn check_workspace_replay_step() {
    let paused = workspace_replay_step(true, true, None);
    let absent = workspace_replay_step(false, false, None);
    let fresh = workspace_replay_step(false, true, None);
    let failed = workspace_replay_step(false, true, Some(false));
    let stored = workspace_replay_step(false, true, Some(true));
    let outranks = workspace_replay_step(true, true, Some(true));
    assert(paused is CoveredByPause && absent is Missing && fresh is Decode && failed is Missing && stored is CheckLoss && outranks is CoveredByPause); // checks workspace_replay_step_rule with workspace_displacement_client::check_workspace_replay_step in workspace_displacement::pause_precedes_the_single_replay_decode
}

pub fn check_workspace_needs_loss() {
    let pause = WorkspacePinnedStop { recorded_pause: true, recorded_runtime_loss: false };
    let loss = WorkspacePinnedStop { recorded_pause: false, recorded_runtime_loss: true };
    let missing = WorkspacePinnedStop { recorded_pause: false, recorded_runtime_loss: false };
    let covered = [pause, loss];
    let uncovered = [pause, loss, missing];
    let complete = workspace_needs_loss(&covered);
    let incomplete = workspace_needs_loss(&uncovered);
    let empty = workspace_needs_loss(&[]);
    proof {
        assert forall|i: int| 0 <= i < covered@.len()
            implies #[trigger] pinned_stop_covered(covered@[i]) by {
            assert(i == 0 || i == 1);
        }
        assert(!pinned_stop_covered(uncovered@[2]));
    }
    assert(!complete && incomplete && !empty); // checks workspace_needs_loss_rule with workspace_displacement_client::check_workspace_needs_loss in workspace_displacement::pause_precedes_the_single_replay_decode
}

pub fn check_workspace_observation() {
    proof { reveal_strlit("a"); reveal_strlit("b"); }
    let own = ("a", "a");
    let other = ("a", "b");
    let foreign = workspace_observation(own, other, SandboxStatus::Retired, None, "a");
    let retired = workspace_observation(own, own, SandboxStatus::Retired, Some(Some("b")), "a");
    let retiring = workspace_observation(own, own, SandboxStatus::Retiring, Some(None), "a");
    let absent = workspace_observation(own, own, SandboxStatus::Active, None, "a");
    let decode = workspace_observation(own, own, SandboxStatus::Active, Some(None), "a");
    let wrong = workspace_observation(own, own, SandboxStatus::Active, Some(Some("b")), "a");
    let exact = workspace_observation(own, own, SandboxStatus::Active, Some(Some("a")), "a");
    let ghost all = foreign is Conflict && retired is Continue && retiring is Continue && absent is Continue
        && decode is Decode && wrong is Conflict && exact is CheckStop;
    assert(all); // checks workspace_observation_rule with workspace_displacement_client::check_workspace_observation in workspace_displacement::claim_identity_precedes_retirement_and_target_decoding
}

pub fn check_workspace_reconcile() {
    let absent = workspace_reconcile(false, None);
    let read = workspace_reconcile(true, None);
    let ordinary = workspace_reconcile(true, Some(WorkspaceDisplacement::Continue));
    let saved = workspace_reconcile(true, Some(WorkspaceDisplacement::SettleInterrupted));
    let wait = workspace_reconcile(true, Some(WorkspaceDisplacement::WaitForStop));
    assert(absent is Continue && read is ReadParent && ordinary is Continue && saved is PublishStored && wait is ReadPause); // checks workspace_reconcile_rule with workspace_displacement_client::check_workspace_reconcile in workspace_displacement::stop_sources_preserve_current_pause_priority
}

pub fn check_workspace_stop_action() {
    let absent = workspace_stop_action::<u8>(WorkspaceStopObservation::Current(None));
    let blocked = workspace_stop_action::<u8>(WorkspaceStopObservation::Current(Some(None)));
    let current = workspace_stop_action(WorkspaceStopObservation::Current(Some(Some(7u8))));
    let historical = workspace_stop_action(WorkspaceStopObservation::Historical(Some(8u8)));
    let probe = workspace_stop_action::<u8>(WorkspaceStopObservation::Historical(None));
    let replacement = workspace_stop_action(WorkspaceStopObservation::Replacement(Some(9u8)));
    let none = workspace_stop_action::<u8>(WorkspaceStopObservation::Replacement(None));
    let ghost all = absent is ReadHistorical && blocked is Wait && current == WorkspaceStopAction::Publish(7u8)
        && historical == WorkspaceStopAction::Publish(8u8) && probe is ObserveReplacement
        && replacement == WorkspaceStopAction::Publish(9u8) && none is Wait;
    assert(all); // checks workspace_stop_action_rule with workspace_displacement_client::check_workspace_stop_action in workspace_displacement::stop_sources_preserve_current_pause_priority
}

pub fn check_workspace_physical_action() {
    proof { reveal_strlit("a"); reveal_strlit("b"); reveal_strlit(""); }
    let pin = WorkspaceRuntimePin { sandbox_id: "a", runtime_id: "a", generation: 4, boot_id: "a", home_identity: "a" };
    let pod = WorkspaceCapturedPod { operation: "a", runtime: pin, member_uid: "a", pod_uid: "a", request_digest: "a" };
    let predecessor = WorkspacePredecessorIdentity { member_uid: "a", generation: 4, home_identity: "a", request_sha256: "a" };
    let exact = WorkspacePhysicalEvidence::Loss {
        captured: pod, stored: Some(pod), revive_operation: "a", originating_fence: 5, member: Some("a"),
        predecessor, stopped_version: "a", permit_version: "a", permit: None,
    };
    let pause = workspace_physical_action(pin, WorkspacePhysicalEvidence::Pause(Some(pin)));
    let no_pause = workspace_physical_action(pin, WorkspacePhysicalEvidence::Pause(None));
    let check = workspace_physical_action(pin, WorkspacePhysicalEvidence::Replacement { captured: pod, stored: Some(pod), verified: None });
    let wrong = workspace_physical_action(pin, WorkspacePhysicalEvidence::Replacement { captured: pod, stored: Some(WorkspaceCapturedPod { pod_uid: "b", ..pod }), verified: Some(true) });
    let verified = workspace_physical_action(pin, WorkspacePhysicalEvidence::Replacement { captured: pod, stored: Some(pod), verified: Some(true) });
    let loss = workspace_physical_action(pin, exact);
    let missing = workspace_physical_action(pin, WorkspacePhysicalEvidence::Loss {
        captured: pod, stored: Some(pod), revive_operation: "", originating_fence: 5, member: Some("a"),
        predecessor, stopped_version: "a", permit_version: "a", permit: Some(true),
    });
    let zero = workspace_physical_action(pin, WorkspacePhysicalEvidence::Loss {
        captured: pod, stored: Some(pod), revive_operation: "a", originating_fence: 0, member: Some("a"),
        predecessor, stopped_version: "a", permit_version: "a", permit: Some(true),
    });
    let accepted = workspace_physical_action(pin, WorkspacePhysicalEvidence::Loss {
        captured: pod, stored: Some(pod), revive_operation: "a", originating_fence: 5, member: Some("a"),
        predecessor, stopped_version: "a", permit_version: "a", permit: Some(true),
    });
    let refused = workspace_physical_action(pin, WorkspacePhysicalEvidence::Loss {
        captured: pod, stored: Some(pod), revive_operation: "a", originating_fence: 5, member: Some("a"),
        predecessor, stopped_version: "a", permit_version: "a", permit: Some(false),
    });
    let ghost all = pause is Accept && no_pause is Conflict && check is CheckReplacement && wrong is Conflict
        && verified is Accept && loss is CheckPermit && missing is Conflict && zero is Conflict
        && accepted is Accept && refused is Conflict;
    assert(all); // checks workspace_physical_action_rule with workspace_displacement_client::check_workspace_physical_action in workspace_displacement::a_physical_stop_needs_the_original_pod_and_the_exact_resume
}

}
