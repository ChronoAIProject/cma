use cma_operation_runner::workspace::displacement::{
    workspace_displacement, WorkspaceDisplacement, WorkspaceRuntimePin,
};

#[test]
fn settlement_uses_a_stop_for_the_locked_parent() {
    use cma_operation_runner::workspace::displacement::{
        workspace_stop_source, WorkspaceObservedParent, WorkspaceStopSource,
    };
    let exact = WorkspaceObservedParent {
        revision: 7,
        same_runtime: true,
        same_home: true,
        same_status: true,
    };
    assert_eq!(
        workspace_stop_source(7, true, None),
        WorkspaceStopSource::Recorded
    );
    assert_eq!(
        workspace_stop_source(7, false, None),
        WorkspaceStopSource::Refuse
    );
    assert_eq!(
        workspace_stop_source(7, true, Some(exact)),
        WorkspaceStopSource::Recorded
    );
    assert_eq!(
        workspace_stop_source(7, false, Some(exact)),
        WorkspaceStopSource::Observed
    );
    for changed in [
        WorkspaceObservedParent {
            revision: 6,
            ..exact
        },
        WorkspaceObservedParent {
            same_runtime: false,
            ..exact
        },
        WorkspaceObservedParent {
            same_home: false,
            ..exact
        },
        WorkspaceObservedParent {
            same_status: false,
            ..exact
        },
    ] {
        assert_eq!(
            workspace_stop_source(7, true, Some(changed)),
            WorkspaceStopSource::Refuse
        );
        assert_eq!(
            workspace_stop_source(7, false, Some(changed)),
            WorkspaceStopSource::Refuse
        );
    }
}

#[test]
fn displaced_create_uses_only_the_exact_old_runtime() {
    let pin = WorkspaceRuntimePin {
        sandbox_id: "sandbox",
        runtime_id: "runtime",
        generation: 4,
        boot_id: "first",
        home_identity: "home",
    };
    let successor = WorkspaceRuntimePin {
        generation: 5,
        boot_id: "second",
        ..pin
    };
    assert_eq!(
        workspace_displacement(None, Some(successor), None),
        WorkspaceDisplacement::Continue
    );
    assert_eq!(
        workspace_displacement(Some(pin), Some(pin), None),
        WorkspaceDisplacement::Continue
    );
    assert_eq!(
        workspace_displacement(Some(pin), Some(successor), None),
        WorkspaceDisplacement::WaitForStop
    );
    assert_eq!(
        workspace_displacement(Some(pin), None, None),
        WorkspaceDisplacement::WaitForStop
    );
    for foreign in [
        WorkspaceRuntimePin {
            sandbox_id: "foreign",
            ..pin
        },
        WorkspaceRuntimePin {
            runtime_id: "foreign",
            ..pin
        },
        WorkspaceRuntimePin {
            generation: 5,
            ..pin
        },
        WorkspaceRuntimePin {
            boot_id: "foreign",
            ..pin
        },
        WorkspaceRuntimePin {
            home_identity: "foreign",
            ..pin
        },
    ] {
        assert_eq!(
            workspace_displacement(Some(pin), Some(foreign), None),
            WorkspaceDisplacement::WaitForStop
        );
        assert_eq!(
            workspace_displacement(Some(pin), Some(successor), Some(foreign)),
            WorkspaceDisplacement::WaitForStop
        );
    }
    assert_eq!(
        workspace_displacement(Some(pin), Some(pin), Some(pin)),
        WorkspaceDisplacement::Continue
    );
    for current in [None, Some(successor)] {
        assert_eq!(
            workspace_displacement(Some(pin), current, Some(pin)),
            WorkspaceDisplacement::SettleInterrupted
        );
    }
}

#[test]
fn only_missing_stop_for_a_pinned_runtime_loss_resume_defers() {
    use cma_operation_runner::workspace::displacement::{
        resume_workspace_stop, WorkspaceResumeStop,
    };
    assert_eq!(
        resume_workspace_stop(false, true, true, false, None),
        WorkspaceResumeStop::Admit,
    );
    assert_eq!(
        resume_workspace_stop(true, true, true, false, None),
        WorkspaceResumeStop::ObservePins
    );
    assert_eq!(
        resume_workspace_stop(true, true, true, false, Some(true)),
        WorkspaceResumeStop::WaitForStop
    );
    assert_eq!(
        resume_workspace_stop(true, true, true, false, Some(false)),
        WorkspaceResumeStop::Admit
    );
    assert_eq!(
        resume_workspace_stop(true, true, true, true, None),
        WorkspaceResumeStop::Admit
    );
    assert_eq!(
        resume_workspace_stop(true, false, true, false, None),
        WorkspaceResumeStop::Admit
    );
    assert_eq!(
        resume_workspace_stop(true, true, false, false, None),
        WorkspaceResumeStop::Admit
    );
}

#[test]
fn interruption_requires_the_exact_receipt_and_aggregate() {
    use cma_operation_runner::workspace::displacement::interruption_readback;
    assert!(interruption_readback(true, true));
    assert!(!interruption_readback(false, true));
    assert!(!interruption_readback(true, false));
    assert!(!interruption_readback(false, false));
}

#[test]
fn recorded_pause_requires_the_exact_pin() {
    use cma_operation_runner::workspace::displacement::workspace_pause_stop;
    let pin = WorkspaceRuntimePin {
        sandbox_id: "sandbox",
        runtime_id: "runtime",
        generation: 4,
        boot_id: "original",
        home_identity: "home",
    };
    assert!(workspace_pause_stop(pin, pin));
    let wrong_boot = WorkspaceRuntimePin {
        boot_id: "different",
        ..pin
    };
    assert!(!workspace_pause_stop(pin, wrong_boot));
}

#[test]
fn capture_names_the_original_operation_runtime_and_member() {
    use cma_operation_runner::workspace::displacement::{
        workspace_capture_matches, WorkspaceCapturedPod,
    };
    let pin = WorkspaceRuntimePin {
        sandbox_id: "parent",
        runtime_id: "runtime",
        generation: 4,
        boot_id: "boot",
        home_identity: "home",
    };
    let capture = WorkspaceCapturedPod {
        operation: "operation",
        runtime: pin,
        member_uid: "member",
        pod_uid: "pod",
        request_digest: "request",
    };
    assert!(workspace_capture_matches(
        "operation",
        pin,
        "member",
        capture
    ));
    assert!(!workspace_capture_matches(
        "foreign", pin, "member", capture
    ));
    assert!(!workspace_capture_matches(
        "operation",
        pin,
        "foreign",
        capture
    ));
    for different in [
        WorkspaceCapturedPod {
            runtime: WorkspaceRuntimePin {
                generation: 5,
                ..pin
            },
            ..capture
        },
        WorkspaceCapturedPod {
            runtime: WorkspaceRuntimePin {
                boot_id: "other",
                ..pin
            },
            ..capture
        },
        WorkspaceCapturedPod {
            pod_uid: "",
            ..capture
        },
        WorkspaceCapturedPod {
            request_digest: "",
            ..capture
        },
    ] {
        assert!(!workspace_capture_matches(
            "operation",
            pin,
            "member",
            different
        ));
    }
}

#[test]
fn runtime_loss_requires_the_original_request_and_resume_revision() {
    use cma_operation_runner::workspace::displacement::{
        workspace_runtime_loss_predecessor, WorkspacePredecessorIdentity,
    };
    let pin = WorkspacePredecessorIdentity {
        member_uid: "member",
        generation: 4,
        home_identity: "home",
        request_sha256: "request",
    };
    assert!(workspace_runtime_loss_predecessor(
        pin, pin, "member", "version", "version"
    ));
    for foreign in [
        WorkspacePredecessorIdentity {
            member_uid: "other",
            ..pin
        },
        WorkspacePredecessorIdentity {
            generation: 5,
            ..pin
        },
        WorkspacePredecessorIdentity {
            home_identity: "other",
            ..pin
        },
        WorkspacePredecessorIdentity {
            request_sha256: "other",
            ..pin
        },
    ] {
        assert!(!workspace_runtime_loss_predecessor(
            pin, foreign, "member", "version", "version"
        ));
    }
    assert!(!workspace_runtime_loss_predecessor(
        pin, pin, "other", "version", "version"
    ));
    assert!(!workspace_runtime_loss_predecessor(
        pin, pin, "member", "version", "other"
    ));
    assert!(!workspace_runtime_loss_predecessor(
        pin, pin, "member", "", ""
    ));
}

#[test]
fn replacement_stop_matches_the_live_successor() {
    use cma_operation_runner::workspace::displacement::{
        workspace_replacement_stop, WorkspaceReplacementObservation,
    };
    let pin = WorkspaceRuntimePin {
        sandbox_id: "parent",
        runtime_id: "runtime",
        generation: 4,
        boot_id: "original",
        home_identity: "home",
    };
    let current = WorkspaceRuntimePin {
        generation: 5,
        boot_id: "successor",
        ..pin
    };
    let observed = WorkspaceReplacementObservation {
        member_uid: "member",
        provider_version: "version",
        pod_uid: "pod",
        generation: 5,
        boot_id: "successor",
        home_identity: "home",
    };
    assert!(workspace_replacement_stop(
        pin,
        current,
        "member",
        ("member", "old-pod"),
        observed
    ));
    for wrong in [
        WorkspaceReplacementObservation {
            member_uid: "foreign",
            ..observed
        },
        WorkspaceReplacementObservation {
            boot_id: "original",
            ..observed
        },
        WorkspaceReplacementObservation {
            generation: 4,
            ..observed
        },
        WorkspaceReplacementObservation {
            home_identity: "foreign",
            ..observed
        },
        WorkspaceReplacementObservation {
            provider_version: "",
            ..observed
        },
        WorkspaceReplacementObservation {
            pod_uid: "",
            ..observed
        },
    ] {
        assert!(!workspace_replacement_stop(
            pin,
            current,
            "member",
            ("member", "old-pod"),
            wrong
        ));
    }
    for predecessor in [("foreign", "old-pod"), ("member", "pod"), ("member", "")] {
        assert!(!workspace_replacement_stop(
            pin,
            current,
            "member",
            predecessor,
            observed
        ));
    }
    let moved = WorkspaceRuntimePin {
        runtime_id: "elsewhere",
        ..current
    };
    assert!(!workspace_replacement_stop(
        pin,
        moved,
        "member",
        ("member", "old-pod"),
        observed
    ));
}

#[test]
fn stop_record_names_the_exact_workspace_claim() {
    use cma_operation_runner::workspace::displacement::{
        workspace_stop_claim_matches, WorkspaceStopClaim,
    };
    let claim = WorkspaceStopClaim {
        workspace: "workspace",
        owner: "owner",
        originating_fence: 4,
    };
    assert!(workspace_stop_claim_matches(Some(claim), claim, true));
    for changed in [
        WorkspaceStopClaim {
            workspace: "other",
            ..claim
        },
        WorkspaceStopClaim {
            owner: "other",
            ..claim
        },
        WorkspaceStopClaim {
            originating_fence: 5,
            ..claim
        },
    ] {
        assert!(!workspace_stop_claim_matches(Some(claim), changed, true));
    }
    assert!(!workspace_stop_claim_matches(Some(claim), claim, false));
    assert!(!workspace_stop_claim_matches(None, claim, true));
}

#[test]
fn recorded_pause_matches_both_runtime_identities() {
    use cma_operation_runner::workspace::displacement::{
        workspace_recorded_pause, WorkspaceStopClaim,
    };
    let claim = WorkspaceStopClaim {
        workspace: "workspace",
        owner: "owner",
        originating_fence: 4,
    };
    let pin = WorkspaceRuntimePin {
        sandbox_id: "parent",
        runtime_id: "runtime",
        generation: 4,
        boot_id: "first",
        home_identity: "home",
    };
    let different = WorkspaceRuntimePin {
        boot_id: "another",
        ..pin
    };
    assert!(workspace_recorded_pause(
        Some(claim),
        claim,
        true,
        pin,
        pin,
        Some(pin)
    ));
    assert!(!workspace_recorded_pause(
        Some(claim),
        claim,
        true,
        pin,
        different,
        Some(pin)
    ));
    assert!(!workspace_recorded_pause(
        Some(claim),
        claim,
        true,
        pin,
        pin,
        Some(different)
    ));
    assert!(!workspace_recorded_pause(
        Some(claim),
        claim,
        true,
        pin,
        pin,
        None
    ));
    assert!(!workspace_recorded_pause(
        None,
        claim,
        true,
        pin,
        pin,
        Some(pin)
    ));
}

#[test]
fn native_pin_waits_for_an_exact_pod() {
    use cma_operation_runner::workspace::displacement::{native_workspace_pin, NativeWorkspacePin};
    use NativeWorkspacePin::{Refuse, ReuseCapture, SaveCapture, WaitForCapture};
    for target in [None, Some(false), Some(true)] {
        for stored in [None, Some(false), Some(true)] {
            for fresh in [None, Some(false), Some(true)] {
                let wanted = match (target, stored, fresh) {
                    (None, None, Some(true)) | (Some(true), None, Some(true)) => SaveCapture,
                    (Some(true), Some(true), None | Some(true)) => ReuseCapture,
                    (_, None, None) => WaitForCapture,
                    _ => Refuse,
                };
                assert_eq!(native_workspace_pin(target, stored, fresh), wanted);
            }
        }
    }
}

#[test]
fn resume_requires_every_pinned_workspace_stop() {
    use cma_operation_runner::workspace::displacement::{
        workspace_pinned_stops, WorkspacePinnedStop,
    };

    let pause = WorkspacePinnedStop {
        recorded_pause: true,
        recorded_runtime_loss: false,
    };
    let loss = WorkspacePinnedStop {
        recorded_pause: false,
        recorded_runtime_loss: true,
    };
    let missing = WorkspacePinnedStop {
        recorded_pause: false,
        recorded_runtime_loss: false,
    };
    assert!(workspace_pinned_stops(&[]));
    assert!(workspace_pinned_stops(&[pause, loss]));
    assert!(!workspace_pinned_stops(&[missing, loss]));
    assert!(!workspace_pinned_stops(&[pause, missing]));
}

#[test]
fn resume_observes_every_unstopped_capture() {
    use cma_operation_runner::workspace::displacement::{
        workspace_pinned_capture, WorkspacePinnedCapture, WorkspacePredecessorCapture,
    };

    let pause = WorkspacePinnedCapture {
        recorded_pause: true,
        capture: None,
    };
    let missing = WorkspacePinnedCapture {
        recorded_pause: false,
        capture: None,
    };
    let old = WorkspacePinnedCapture {
        recorded_pause: false,
        capture: Some(("member", "old", "request")),
    };
    let other = WorkspacePinnedCapture {
        recorded_pause: false,
        capture: Some(("member", "other", "request")),
    };
    assert_eq!(
        workspace_pinned_capture(&[pause]),
        WorkspacePredecessorCapture::Absent
    );
    assert_eq!(
        workspace_pinned_capture(&[pause, missing]),
        WorkspacePredecessorCapture::Unconfirmed(1)
    );
    assert_eq!(
        workspace_pinned_capture(&[old, missing]),
        WorkspacePredecessorCapture::Unconfirmed(1)
    );
    assert_eq!(
        workspace_pinned_capture(&[old, other]),
        WorkspacePredecessorCapture::Conflict
    );
    assert_eq!(
        workspace_pinned_capture(&[other, old]),
        WorkspacePredecessorCapture::Conflict
    );
    assert_eq!(
        workspace_pinned_capture(&[pause, old, old]),
        WorkspacePredecessorCapture::Use(1)
    );
}

#[test]
fn resume_permit_preserves_replay_and_exact_observation_order() {
    use cma_operation_runner::workspace::displacement::{
        workspace_transition_path, WorkspaceTransitionPath::*,
    };
    let stopped = Some(("member", "version"));
    let foreign = Some(("another", "version"));
    let moved = Some(("member", "next-version"));
    assert_eq!(workspace_transition_path(true, true, None, None, true, None), Replay);
    assert_eq!(workspace_transition_path(false, true, None, None, true, None), ReadStopped);
    assert_eq!(workspace_transition_path(false, true, stopped, None, true, None), Prepare);
    assert_eq!(workspace_transition_path(false, false, None, None, false, None), Prepare);
    assert_eq!(workspace_transition_path(false, false, None, stopped, false, None), Reserve);
    assert_eq!(workspace_transition_path(false, true, stopped, foreign, true, Some(true)), Refuse);
    assert_eq!(workspace_transition_path(false, true, stopped, moved, false, None), Refuse);
    assert_eq!(workspace_transition_path(false, true, stopped, stopped, false, None), Reserve);
    assert_eq!(workspace_transition_path(false, true, stopped, stopped, true, None), ObserveStop);
    assert_eq!(workspace_transition_path(false, true, stopped, stopped, true, Some(false)), Reserve);
    assert_eq!(workspace_transition_path(false, true, stopped, stopped, true, Some(true)), ReserveWithStop);
}

#[test]
fn displacement_claim_binds_ordinary_and_numbered_work() {
    use cma_operation_runner::workspace::displacement::{
        workspace_displacement_claim, WorkspaceDisplacementClaim, WorkspaceStopClaim,
    };
    let claim = WorkspaceDisplacementClaim {
        stored_claim: WorkspaceStopClaim {
            workspace: "workspace",
            owner: "owner",
            originating_fence: 3,
        },
        owner_member: "numbered",
        ordinary_holder: "ordinary",
        ordinary_fence: 6,
        operation: "initialize",
        phase: "executing",
        fence: 4,
        deadline: 200,
        revision: 9,
    };
    assert!(workspace_displacement_claim(claim, Some(claim), false, false));
    assert!(!workspace_displacement_claim(claim, None, false, false));
    assert!(!workspace_displacement_claim(claim, Some(claim), true, false));
    assert!(!workspace_displacement_claim(claim, Some(claim), false, true));
    for changed in [
        WorkspaceDisplacementClaim { phase: "rollback", ..claim },
        WorkspaceDisplacementClaim { operation: "other", ..claim },
        WorkspaceDisplacementClaim { owner_member: "other", ..claim },
        WorkspaceDisplacementClaim { ordinary_holder: "other", ..claim },
        WorkspaceDisplacementClaim { ordinary_fence: 7, ..claim },
        WorkspaceDisplacementClaim { fence: 7, ..claim },
        WorkspaceDisplacementClaim { deadline: 201, ..claim },
        WorkspaceDisplacementClaim { revision: 10, ..claim },
        WorkspaceDisplacementClaim { stored_claim: WorkspaceStopClaim { originating_fence: 4, ..claim.stored_claim }, ..claim },
    ] {
        assert!(!workspace_displacement_claim(claim, Some(changed), false, false));
    }
}

#[test]
fn runtime_loss_admission_names_the_original_binding() {
    use cma_operation_runner::workspace::displacement::{
        workspace_runtime_loss_source, WorkspacePredecessorIdentity, WorkspaceRuntimeLossSource,
    };
    let stopped = WorkspacePredecessorIdentity {
        member_uid: "member",
        generation: 4,
        home_identity: "home",
        request_sha256: "request",
    };
    let source = WorkspaceRuntimeLossSource {
        binding_generation: Some(4),
        binding_image: "original",
        home_identity: "home",
        boot_id: "boot",
        stopped_image: "original",
        permit_member: "member",
    };
    let accepted = |runtime_loss, source| {
        workspace_runtime_loss_source(runtime_loss, source, stopped, stopped, "member", "version", "version")
    };
    assert!(accepted(true, source));
    assert!(!accepted(false, source));
    for changed in [
        WorkspaceRuntimeLossSource { binding_generation: Some(5), ..source },
        WorkspaceRuntimeLossSource { binding_image: "other", ..source },
        WorkspaceRuntimeLossSource { home_identity: "other", ..source },
        WorkspaceRuntimeLossSource { boot_id: "", ..source },
        WorkspaceRuntimeLossSource { permit_member: "other", ..source },
    ] {
        assert!(!accepted(true, changed));
    }
}

#[test]
fn locked_claim_and_stop_are_both_required_for_interruption() {
    use cma_operation_runner::workspace::displacement::{
        workspace_interruption_write, WorkspaceDisplacement, WorkspaceInterruptionWrite::*,
    };
    assert_eq!(workspace_interruption_write(true, None), CheckStop);
    assert_eq!(workspace_interruption_write(false, None), Refuse);
    assert_eq!(workspace_interruption_write(true, Some(WorkspaceDisplacement::SettleInterrupted)), Publish);
    assert_eq!(workspace_interruption_write(false, Some(WorkspaceDisplacement::SettleInterrupted)), Refuse);
    assert_eq!(workspace_interruption_write(true, Some(WorkspaceDisplacement::WaitForStop)), Refuse);
    assert_eq!(workspace_interruption_write(true, Some(WorkspaceDisplacement::Continue)), Refuse);
}

#[test]
fn only_exact_workspace_initializations_enter_the_stop_scan() {
    use cma_operation_runner::workspace::displacement::{workspace_pin_candidate, WorkspacePinCandidate};

    let pinned = WorkspaceRuntimePin {
        sandbox_id: "parent", runtime_id: "runtime", generation: 4, boot_id: "boot", home_identity: "home",
    };
    let candidate = WorkspacePinCandidate {
        sandbox: "parent", record_sandbox: "parent", owner: "owner", record_owner: "owner",
        status: "preparing", kind: "create_workspace", operation: "op", target_operation: "op",
        has_originating_fence: true, runtime: pinned,
    };
    assert!(workspace_pin_candidate(candidate, pinned, "owner"));
    for changed in [
        WorkspacePinCandidate { record_sandbox: "foreign", ..candidate },
        WorkspacePinCandidate { record_owner: "foreign", ..candidate },
        WorkspacePinCandidate { status: "ready", ..candidate },
        WorkspacePinCandidate { kind: "remove_workspace", ..candidate },
        WorkspacePinCandidate { operation: "foreign", ..candidate },
        WorkspacePinCandidate { has_originating_fence: false, ..candidate },
        WorkspacePinCandidate { runtime: WorkspaceRuntimePin { generation: 5, ..pinned }, ..candidate },
    ] {
        assert!(!workspace_pin_candidate(changed, pinned, "owner"));
    }
}

#[test]
fn historical_pause_requires_the_exact_predecessor_and_home() {
    use cma_operation_runner::workspace::displacement::workspace_historical_pause;
    let pin = WorkspaceRuntimePin {
        sandbox_id: "parent", runtime_id: "runtime", generation: 4, boot_id: "boot", home_identity: "home",
    };
    assert!(workspace_historical_pause(pin, pin, "home", true, true));
    assert!(!workspace_historical_pause(pin, pin, "foreign", true, true));
    assert!(!workspace_historical_pause(pin, pin, "home", false, true));
    assert!(!workspace_historical_pause(pin, pin, "home", true, false));
    assert!(!workspace_historical_pause(
        pin, WorkspaceRuntimePin { boot_id: "another", ..pin }, "home", true, true,
    ));
}

#[test]
fn runtime_loss_replay_requires_the_exact_workspace_and_pod() {
    use cma_operation_runner::workspace::displacement::{
        workspace_recorded_runtime_loss, WorkspaceCapturedPod, WorkspaceStopClaim,
    };
    let runtime = WorkspaceRuntimePin {
        sandbox_id: "parent", runtime_id: "runtime", generation: 4, boot_id: "boot", home_identity: "home",
    };
    let capture = WorkspaceCapturedPod {
        operation: "op", runtime, member_uid: "member", pod_uid: "pod", request_digest: "request",
    };
    let claim = WorkspaceStopClaim { workspace: "workspace", owner: "owner", originating_fence: 3 };
    assert!(workspace_recorded_runtime_loss(Some(claim), claim, true, true, capture, Some(capture)));
    assert!(!workspace_recorded_runtime_loss(Some(claim), claim, true, false, capture, Some(capture)));
    assert!(!workspace_recorded_runtime_loss(Some(claim), claim, false, true, capture, Some(capture)));
    assert!(!workspace_recorded_runtime_loss(Some(claim), claim, true, true, capture, None));
    assert!(!workspace_recorded_runtime_loss(
        Some(claim), WorkspaceStopClaim { originating_fence: 4, ..claim },
        true, true, capture, Some(capture),
    ));
    assert!(!workspace_recorded_runtime_loss(
        Some(claim), claim, true, true, capture, Some(WorkspaceCapturedPod { pod_uid: "other", ..capture }),
    ));
}

fn replacement_evidence() -> (
    WorkspaceRuntimePin<'static>,
    cma_operation_runner::workspace::displacement::WorkspaceSuccessor<'static>,
    cma_operation_runner::workspace::displacement::WorkspaceReplacementObservation<'static>,
) {
    use cma_operation_runner::workspace::displacement::{
        WorkspaceReplacementObservation, WorkspaceSuccessor, WorkspaceSuccessorBinding,
    };
    use cma_sandbox_domain::status::SandboxStatus;
    let pinned = WorkspaceRuntimePin {
        sandbox_id: "parent", runtime_id: "runtime", generation: 4,
        boot_id: "original", home_identity: "home",
    };
    let parent = WorkspaceSuccessor {
        status: SandboxStatus::Active, sandbox_id: "parent",
        binding: Some(WorkspaceSuccessorBinding {
            runtime_id: "runtime", generation: Some(5), boot_id: Some("successor"),
        }),
        native_member: Some("member"), home_identity: Some("home"),
    };
    let provider = WorkspaceReplacementObservation {
        member_uid: "member", provider_version: "version", pod_uid: "successor-pod",
        generation: 5, boot_id: "successor", home_identity: "home",
    };
    (pinned, parent, provider)
}

#[test]
fn replacement_verification_requires_active_binding_and_the_exact_provider() {
    use cma_operation_runner::workspace::displacement::{
        workspace_replacement_match, WorkspaceReplacementMatch, WorkspaceReplacementObservation,
        WorkspaceSuccessor, WorkspaceSuccessorBinding,
    };
    use cma_sandbox_domain::status::SandboxStatus;
    let (pinned, parent, provider) = replacement_evidence();
    let predecessor = ("member", "original-pod");
    let check = |parent, provider| workspace_replacement_match(pinned, parent, predecessor, provider);
    let binding = parent.binding.unwrap();
    assert_eq!(check(parent, provider), WorkspaceReplacementMatch::Matched);
    assert_eq!(check(WorkspaceSuccessor { home_identity: None, ..parent }, provider), WorkspaceReplacementMatch::ReadIdentity);
    for incomplete in [
        WorkspaceSuccessor { status: SandboxStatus::Retired, ..parent },
        WorkspaceSuccessor { binding: None, ..parent },
        WorkspaceSuccessor { binding: Some(WorkspaceSuccessorBinding { generation: None, ..binding }), ..parent },
        WorkspaceSuccessor { binding: Some(WorkspaceSuccessorBinding { boot_id: None, ..binding }), ..parent },
        WorkspaceSuccessor { native_member: None, ..parent },
        WorkspaceSuccessor { sandbox_id: "foreign", ..parent },
        WorkspaceSuccessor { home_identity: Some("foreign"), ..parent },
    ] {
        assert_eq!(check(incomplete, provider), WorkspaceReplacementMatch::Refuse);
    }
    for mismatch in [
        WorkspaceReplacementObservation { member_uid: "foreign", ..provider },
        WorkspaceReplacementObservation { boot_id: "original", ..provider },
        WorkspaceReplacementObservation { pod_uid: "original-pod", ..provider },
    ] {
        assert_eq!(check(parent, mismatch), WorkspaceReplacementMatch::Refuse);
    }
}

#[test]
fn provider_is_queried_only_for_the_current_successor() {
    use cma_operation_runner::workspace::displacement::{
        workspace_replacement_probe, WorkspaceReplacementProbe as Action, WorkspaceSuccessor,
        WorkspaceSuccessorBinding,
    };
    use cma_sandbox_domain::status::SandboxStatus;
    let (pinned, parent, _) = replacement_evidence();
    let binding = parent.binding.unwrap();
    assert_eq!(workspace_replacement_probe(false, parent, None), Action::NoStop);
    assert_eq!(workspace_replacement_probe(true, parent, None), Action::ReadTarget);
    assert_eq!(workspace_replacement_probe(true, parent, Some((pinned, false))), Action::NoStop);
    let evidence = Some((pinned, true));
    assert_eq!(workspace_replacement_probe(true, WorkspaceSuccessor { home_identity: None, ..parent }, evidence), Action::ReadIdentity);
    assert_eq!(workspace_replacement_probe(true, parent, evidence), Action::Query("successor"));
    for invalid in [
        WorkspaceSuccessor { status: SandboxStatus::Paused, ..parent },
        WorkspaceSuccessor { native_member: None, ..parent },
        WorkspaceSuccessor { home_identity: Some("foreign"), ..parent },
        WorkspaceSuccessor { binding: Some(WorkspaceSuccessorBinding { runtime_id: "other", ..binding }), ..parent },
        WorkspaceSuccessor { binding: Some(WorkspaceSuccessorBinding { boot_id: Some("original"), ..binding }), ..parent },
        WorkspaceSuccessor { binding: Some(WorkspaceSuccessorBinding { generation: None, ..binding }), ..parent },
        WorkspaceSuccessor { binding: Some(WorkspaceSuccessorBinding { generation: Some(4), ..binding }), ..parent },
    ] {
        assert_eq!(workspace_replacement_probe(true, invalid, evidence), Action::NoStop);
    }
}

#[test]
fn pause_precedes_the_single_replay_decode() {
    use cma_operation_runner::workspace::displacement::{
        workspace_needs_loss, workspace_replay_step, WorkspacePinnedStop, WorkspaceReplayStep as Step,
    };
    for (pause, replay, decoded, expected) in [
        (true, true, None, Step::CoveredByPause),
        (true, true, Some(true), Step::CoveredByPause),
        (false, false, None, Step::Missing),
        (false, true, None, Step::Decode),
        (false, true, Some(false), Step::Missing),
        (false, true, Some(true), Step::CheckLoss),
    ] {
        assert_eq!(workspace_replay_step(pause, replay, decoded), expected);
    }
    let pause = WorkspacePinnedStop { recorded_pause: true, recorded_runtime_loss: false };
    let loss = WorkspacePinnedStop { recorded_pause: false, recorded_runtime_loss: true };
    let missing = WorkspacePinnedStop { recorded_pause: false, recorded_runtime_loss: false };
    assert!(!workspace_needs_loss(&[]));
    assert!(!workspace_needs_loss(&[pause, loss]));
    assert!(workspace_needs_loss(&[pause, loss, missing]));
}

#[test]
fn claim_identity_precedes_retirement_and_target_decoding() {
    use cma_operation_runner::workspace::displacement::{workspace_observation, WorkspaceObservation as Step};
    use cma_sandbox_domain::status::SandboxStatus;
    let own = ("sandbox", "owner");
    for (parent, status, pin, expected) in [
        (("sandbox", "foreign"), SandboxStatus::Retired, None, Step::Conflict),
        (("foreign", "owner"), SandboxStatus::Retiring, Some(None), Step::Conflict),
        (own, SandboxStatus::Retired, Some(Some("foreign")), Step::Continue),
        (own, SandboxStatus::Retiring, Some(None), Step::Continue),
        (own, SandboxStatus::Active, None, Step::Continue),
        (own, SandboxStatus::Active, Some(None), Step::Decode),
        (own, SandboxStatus::Active, Some(Some("foreign")), Step::Conflict),
        (own, SandboxStatus::Active, Some(Some("operation")), Step::CheckStop),
    ] {
        assert_eq!(workspace_observation(own, parent, status, pin, "operation"), expected);
    }
}

#[test]
fn stop_sources_preserve_current_pause_priority() {
    use cma_operation_runner::workspace::displacement::{
        workspace_reconcile, workspace_stop_action, WorkspaceReconcile as Route,
        WorkspaceStopAction as Action, WorkspaceStopObservation as Observation,
    };
    assert_eq!(workspace_reconcile(false, None), Route::Continue);
    assert_eq!(workspace_reconcile(true, None), Route::ReadParent);
    assert_eq!(workspace_reconcile(true, Some(WorkspaceDisplacement::Continue)), Route::Continue);
    assert_eq!(workspace_reconcile(true, Some(WorkspaceDisplacement::SettleInterrupted)), Route::PublishStored);
    assert_eq!(workspace_reconcile(true, Some(WorkspaceDisplacement::WaitForStop)), Route::ReadPause);
    for (sample, expected) in [
        (Observation::Current(None), Action::ReadHistorical),
        (Observation::Current(Some(None)), Action::Wait),
        (Observation::Current(Some(Some(7))), Action::Publish(7)),
        (Observation::Historical(None), Action::ObserveReplacement),
        (Observation::Historical(Some(8)), Action::Publish(8)),
        (Observation::Replacement(None), Action::Wait),
        (Observation::Replacement(Some(9)), Action::Publish(9)),
    ] {
        assert_eq!(workspace_stop_action(sample), expected);
    }
}

#[test]
fn a_physical_stop_needs_the_original_pod_and_the_exact_resume() {
    use cma_operation_runner::workspace::displacement::{
        workspace_physical_action, WorkspaceCapturedPod, WorkspacePhysicalAction as Action,
        WorkspacePhysicalEvidence as Evidence, WorkspacePredecessorIdentity,
    };
    let (pin, _, _) = replacement_evidence();
    let captured = WorkspaceCapturedPod {
        operation: "create", runtime: pin, member_uid: "member", pod_uid: "pod",
        request_digest: "request",
    };
    let stopped = WorkspacePredecessorIdentity {
        member_uid: "member", generation: 4, home_identity: "home", request_sha256: "request",
    };
    let loss = |stored, revive_operation, originating_fence, member, stopped_version, permit| {
        Evidence::Loss {
            captured, stored, revive_operation, originating_fence, member, predecessor: stopped,
            stopped_version, permit_version: "version", permit,
        }
    };
    for (evidence, expected) in [
        (Evidence::Pause(Some(pin)), Action::Accept),
        (Evidence::Pause(None), Action::Conflict),
        (Evidence::Pause(Some(WorkspaceRuntimePin { boot_id: "other", ..pin })), Action::Conflict),
        (Evidence::Replacement { captured, stored: None, verified: None }, Action::Conflict),
        (Evidence::Replacement { captured, stored: Some(captured), verified: None }, Action::CheckReplacement),
        (Evidence::Replacement { captured, stored: Some(captured), verified: Some(false) }, Action::Conflict),
        (Evidence::Replacement { captured, stored: Some(captured), verified: Some(true) }, Action::Accept),
        (loss(Some(captured), "", 7, Some("member"), "version", Some(true)), Action::Conflict),
        (loss(Some(captured), "revive", 0, Some("member"), "version", Some(true)), Action::Conflict),
        (loss(Some(captured), "revive", 7, None, "version", Some(true)), Action::Conflict),
        (loss(Some(captured), "revive", 7, Some("member"), "foreign", Some(true)), Action::Conflict),
        (loss(Some(captured), "revive", 7, Some("member"), "version", None), Action::CheckPermit),
        (loss(Some(captured), "revive", 7, Some("member"), "version", Some(false)), Action::Conflict),
        (loss(Some(captured), "revive", 7, Some("member"), "version", Some(true)), Action::Accept),
    ] {
        assert_eq!(workspace_physical_action(pin, evidence), expected);
    }
    for other in [
        WorkspaceCapturedPod { pod_uid: "foreign", ..captured },
        WorkspaceCapturedPod { request_digest: "foreign", ..captured },
        WorkspaceCapturedPod { member_uid: "foreign", ..captured },
        WorkspaceCapturedPod { operation: "foreign", ..captured },
        WorkspaceCapturedPod { runtime: WorkspaceRuntimePin { generation: 5, ..pin }, ..captured },
    ] {
        assert_eq!(
            workspace_physical_action(pin, loss(Some(other), "revive", 7, Some("member"), "version", Some(true))),
            Action::Conflict,
        );
    }
}
