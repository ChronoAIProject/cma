use cma_sandbox_domain::status::SandboxStatus;
use cma_operation_runner::workspace::displacement_choices::*;

fn pin(boot: &str, generation: u64) -> WorkspaceRuntimePin<'_> {
    WorkspaceRuntimePin {
        sandbox_id: "sandbox",
        runtime_id: "runtime",
        generation,
        boot_id: boot,
        home_identity: "home",
    }
}

fn pod() -> ObservedPod<'static> {
    ObservedPod {
        sandbox_id: "parent",
        runtime_id: "runtime",
        generation: 4,
        boot_id: "boot",
        home_identity: "home",
        member_uid: "member",
        pod_uid: "pod",
        request_digest: "request",
    }
}

fn boundaries() {
    let observed = pod();
    assert!(workspace_pod_for_effect(
        "operation", "operation", "parent", "runtime", 4, "boot", "home", Some("member"), observed,
    ));
    assert!(!workspace_pod_for_effect(
        "operation", "operation", "parent", "runtime", 4, "boot", "home", None, observed,
    ));
    assert!(!workspace_pod_for_effect(
        "recorded", "operation", "parent", "runtime", 4, "boot", "home", Some("member"), observed,
    ));

    assert!(stopped_predecessor_matches(
        "member", 4, "home", "request", "member", 4, "home", "request", "member", "version", "version",
    ));
    assert!(!stopped_predecessor_matches(
        "member", 4, "home", "request", "member", 4, "home", "other", "member", "version", "version",
    ));
    assert!(!stopped_predecessor_matches(
        "member", 4, "home", "request", "member", 4, "home", "request", "member", "", "",
    ));

    let projected = pause_runtime_projection("binding", "sandbox", 9, "boot", "home");
    assert_eq!(projected.runtime_id, "binding");
    assert_eq!(projected.sandbox_id, "sandbox");
    assert_eq!(projected.generation, 9);
    assert_eq!(projected.boot_id, "boot");
    assert_eq!(projected.home_identity, "home");

    assert!(matches!(
        pinned_initialization_selector("owner", pin("boot", i64::MAX as u64)),
        PinnedInitialization::Selector(selector)
            if selector.status == "preparing" && selector.op_kind == "create_workspace"
    ));
    assert!(matches!(
        pinned_initialization_selector("owner", pin("boot", (i64::MAX as u64).saturating_add(1))),
        PinnedInitialization::GenerationExceedsBsonRange
    ));

    let claim = WorkspaceStopClaim { workspace: "workspace", owner: "owner", originating_fence: 3 };
    let saved = pin("boot", 4);
    assert!(pinned_pause_is_recorded(
        RecordedPhysical::Pause(Some(saved)), Some(claim), claim, true, saved, saved,
    ));
    assert!(!pinned_pause_is_recorded(
        RecordedPhysical::Unreadable, Some(claim), claim, true, saved, saved,
    ));
    assert!(!pinned_pause_is_recorded(
        RecordedPhysical::Other, Some(claim), claim, true, saved, saved,
    ));
    assert!(!pinned_pause_is_recorded(
        RecordedPhysical::Pause(None), Some(claim), claim, true, saved, saved,
    ));

    assert!(matches!(
        claimed_effect_selector("id", u64::MAX, "operation", "member", LeasePhase::Executing, 5, 8, u64::MAX),
        ClaimedEffect::RevisionExceedsBsonRange
    ));
    assert!(matches!(
        claimed_effect_selector("id", 3, "operation", "member", LeasePhase::FencingRollback, 5, 8, u64::MAX),
        ClaimedEffect::FenceExceedsBsonRange
    ));
    assert_eq!(
        range_refusal_text(BsonRangeField::StoppedRuntimeGeneration),
        "stopped Runtime generation exceeds the BSON integer range",
    );
    assert_eq!(
        range_refusal_text(BsonRangeField::WorkspaceClaimRevision),
        "Workspace claim revision exceeds the BSON integer range",
    );
    assert_eq!(
        range_refusal_text(BsonRangeField::WorkspaceOriginatingFence),
        "Workspace originating fence exceeds the BSON integer range",
    );
    assert!(matches!(
        claimed_effect_failure(StoredAdmissionFailure::Domain),
        ReportedAdmissionFailure::Domain
    ));
    assert!(matches!(
        claimed_effect_failure(StoredAdmissionFailure::Driver),
        ReportedAdmissionFailure::Unavailable
    ));
    assert!(matches!(
        claimed_effect_failure(StoredAdmissionFailure::Retry),
        ReportedAdmissionFailure::Unavailable
    ));

    assert!(matches!(
        observe_target_presence("sandbox", "owner", "other", "owner", SandboxStatus::Active, true, "operation"),
        ObserveStep::Conflict
    ));
    assert!(matches!(
        observe_target_presence("sandbox", "owner", "sandbox", "owner", SandboxStatus::Retired, true, "operation"),
        ObserveStep::Continue
    ));
    assert!(matches!(
        observe_target_presence("sandbox", "owner", "sandbox", "owner", SandboxStatus::Retiring, false, "operation"),
        ObserveStep::Continue
    ));
    assert!(matches!(
        observe_target_presence("sandbox", "owner", "sandbox", "owner", SandboxStatus::Active, true, "operation"),
        ObserveStep::DecodeTarget
    ));
    assert!(matches!(
        observe_target_presence("sandbox", "owner", "sandbox", "owner", SandboxStatus::Active, false, "operation"),
        ObserveStep::Continue
    ));
    assert!(matches!(
        observe_decoded_target("sandbox", "owner", "sandbox", "owner", SandboxStatus::Active, "operation", "operation"),
        ObserveStep::ReadCurrentTarget
    ));
    assert!(matches!(
        observe_decoded_target("sandbox", "owner", "sandbox", "owner", SandboxStatus::Active, "other", "operation"),
        ObserveStep::Conflict
    ));
    assert!(matches!(observe_current_target(CurrentRead::NotReady), ObserveStep::CurrentAbsent));
    assert!(matches!(observe_current_target(CurrentRead::Failed), ObserveStep::ReturnCurrentFailure));
    assert!(matches!(observe_current_target(CurrentRead::Ready), ObserveStep::DecodeCurrentDocument));
    assert!(matches!(observe_stop_shape(StopShape::NotDocument), ObserveStep::CorruptStopDocument));
    assert!(matches!(observe_stop_shape(StopShape::Absent), ObserveStep::MissingStop));
    let other_claim = WorkspaceStopClaim { originating_fence: 4, ..claim };
    assert!(matches!(observe_stop_claim(Some(claim), other_claim, true), ObserveStep::Conflict));
    assert!(matches!(observe_stop_claim(Some(claim), claim, true), ObserveStep::DecodePhysical));
    assert!(matches!(
        observe_physical_entry(PhysicalClass::Loss { member: None }),
        ObserveStep::ConflictBeforePod
    ));
    assert!(matches!(
        observe_physical_entry(PhysicalClass::Loss { member: Some("member") }),
        ObserveStep::ReadLossPod
    ));
    assert_eq!(
        observe_physical_followup(PhysicalPath::Loss, WorkspacePhysicalAction::CheckPermit, false),
        PhysicalFollowup::CheckPermit,
    );
    assert_eq!(
        observe_physical_followup(PhysicalPath::Loss, WorkspacePhysicalAction::CheckPermit, true),
        PhysicalFollowup::Conflict,
    );
    assert_eq!(
        observe_physical_followup(PhysicalPath::Replacement, WorkspacePhysicalAction::CheckPermit, false),
        PhysicalFollowup::Conflict,
    );
    assert_eq!(
        observe_physical_followup(PhysicalPath::Replacement, WorkspacePhysicalAction::CheckReplacement, false),
        PhysicalFollowup::CheckReplacement,
    );
    let other = pin("other", 4);
    assert!(matches!(
        observe_displacement(saved, Some(other), Some(saved)),
        WorkspaceDisplacement::SettleInterrupted
    ));
    assert!(matches!(
        observe_displacement(saved, Some(other), None),
        WorkspaceDisplacement::WaitForStop
    ));
    assert!(matches!(
        observe_displacement(saved, Some(saved), None),
        WorkspaceDisplacement::Continue
    ));
}

#[cfg(not(displacement_choice_harness))]
#[test]
fn missing_member_refuses_the_pod() { boundaries(); }
#[cfg(not(displacement_choice_harness))]
#[test]
fn predecessor_keeps_request_and_version() { boundaries(); }
#[cfg(not(displacement_choice_harness))]
#[test]
fn pause_projection_uses_the_binding_runtime() { boundaries(); }
#[cfg(not(displacement_choice_harness))]
#[test]
fn oversized_generation_refuses_the_pin() { boundaries(); }
#[cfg(not(displacement_choice_harness))]
#[test]
fn unreadable_stop_is_not_a_recorded_pause() { boundaries(); }
#[cfg(not(displacement_choice_harness))]
#[test]
fn revision_is_signed_before_the_fence() { boundaries(); }
#[cfg(not(displacement_choice_harness))]
#[test]
fn range_text_keeps_the_original_field() { boundaries(); }
#[cfg(not(displacement_choice_harness))]
#[test]
fn driver_and_retry_are_unavailable() { boundaries(); }
#[cfg(not(displacement_choice_harness))]
#[test]
fn foreign_parent_conflicts_before_decode() { boundaries(); }
#[cfg(not(displacement_choice_harness))]
#[test]
fn only_the_saved_operation_continues() { boundaries(); }
#[cfg(not(displacement_choice_harness))]
#[test]
fn not_ready_is_an_absent_current_target() { boundaries(); }
#[cfg(not(displacement_choice_harness))]
#[test]
fn non_document_stop_is_corrupt() { boundaries(); }
#[cfg(not(displacement_choice_harness))]
#[test]
fn stop_claim_uses_the_originating_fence() { boundaries(); }
#[cfg(not(displacement_choice_harness))]
#[test]
fn missing_member_conflicts_before_the_pod() { boundaries(); }
#[cfg(not(displacement_choice_harness))]
#[test]
fn permit_recheck_stays_on_the_loss_path() { boundaries(); }
#[cfg(not(displacement_choice_harness))]
#[test]
fn decoded_target_settles_only_the_same_pin() { boundaries(); }

#[cfg(displacement_choice_harness)]
fn main() { boundaries(); }
