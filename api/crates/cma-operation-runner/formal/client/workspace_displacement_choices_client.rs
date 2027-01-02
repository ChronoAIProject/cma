use cma_sandbox_domain::status::SandboxStatus;
use cma_operation_runner::workspace::displacement_choices::*;
use vstd::prelude::*;

verus! {

fn sample_pin(boot: &str) -> (result: WorkspaceRuntimePin<'_>)
    ensures
        result.sandbox_id@ == "sandbox"@,
        result.runtime_id@ == "runtime"@,
        result.generation == 4,
        result.boot_id@ == boot@,
        result.home_identity@ == "home"@,
{
    proof {
        reveal_strlit("sandbox");
        reveal_strlit("runtime");
        reveal_strlit("home");
    }
    WorkspaceRuntimePin {
        sandbox_id: "sandbox",
        runtime_id: "runtime",
        generation: 4,
        boot_id: boot,
        home_identity: "home",
    }
}

fn sample_pod() -> (result: ObservedPod<'static>)
    ensures
        result.sandbox_id@ == "parent"@,
        result.runtime_id@ == "runtime"@,
        result.generation == 4,
        result.boot_id@ == "boot"@,
        result.home_identity@ == "home"@,
        result.member_uid@ == "member"@,
        result.pod_uid@ == "pod"@,
        result.request_digest@ == "request"@,
{
    proof {
        reveal_strlit("parent");
        reveal_strlit("runtime");
        reveal_strlit("boot");
        reveal_strlit("home");
        reveal_strlit("member");
        reveal_strlit("pod");
        reveal_strlit("request");
    }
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

pub fn check_workspace_pod_for_effect() {
    proof {
        reveal_strlit("operation");
        reveal_strlit("recorded");
        reveal_strlit("parent");
        reveal_strlit("runtime");
        reveal_strlit("boot");
        reveal_strlit("home");
        reveal_strlit("member");
        reveal_strlit("pod");
        reveal_strlit("request");
    }
    let pod = sample_pod();
    let exact = workspace_pod_for_effect(
        "operation", "operation", "parent", "runtime", 4, "boot", "home", Some("member"), pod,
    );
    let missing = workspace_pod_for_effect(
        "operation", "operation", "parent", "runtime", 4, "boot", "home", None, pod,
    );
    let other_operation = workspace_pod_for_effect(
        "recorded", "operation", "parent", "runtime", 4, "boot", "home", Some("member"), pod,
    );
    assert(!missing); // checks workspace_pod_for_effect_rule with workspace_displacement_choices_client::check_workspace_pod_for_effect in workspace_displacement_choices::missing_member_refuses_the_pod
    assert(exact && !other_operation);
}

pub fn check_stopped_predecessor_matches() {
    proof {
        reveal_strlit("member");
        reveal_strlit("home");
        reveal_strlit("request");
        reveal_strlit("other");
        reveal_strlit("version");
    }
    let exact = stopped_predecessor_matches(
        "member", 4, "home", "request", "member", 4, "home", "request", "member", "version", "version",
    );
    let other_request = stopped_predecessor_matches(
        "member", 4, "home", "request", "member", 4, "home", "other", "member", "version", "version",
    );
    let empty_version = stopped_predecessor_matches(
        "member", 4, "home", "request", "member", 4, "home", "request", "member", "", "version",
    );
    assert(!other_request); // checks stopped_predecessor_matches_rule with workspace_displacement_choices_client::check_stopped_predecessor_matches in workspace_displacement_choices::predecessor_keeps_request_and_version
    assert(exact && !empty_version);
}

pub fn check_pause_runtime_projection() {
    proof {
        reveal_strlit("binding");
        reveal_strlit("sandbox");
        reveal_strlit("boot");
        reveal_strlit("home");
    }
    let projected = pause_runtime_projection("binding", "sandbox", 9, "boot", "home");
    assert(projected.runtime_id@ == "binding"@); // checks pause_runtime_projection_rule with workspace_displacement_choices_client::check_pause_runtime_projection in workspace_displacement_choices::pause_projection_uses_the_binding_runtime
    assert(projected.sandbox_id@ == "sandbox"@ && projected.generation == 9);
    assert(projected.boot_id@ == "boot"@ && projected.home_identity@ == "home"@);
}

pub fn check_pinned_initialization_selector() {
    proof {
        reveal_strlit("owner");
        reveal_strlit("sandbox");
        reveal_strlit("runtime");
        reveal_strlit("boot");
        reveal_strlit("home");
        reveal_strlit("preparing");
        reveal_strlit("create_workspace");
    }
    let over = pinned_initialization_selector("owner", WorkspaceRuntimePin {
        sandbox_id: "sandbox", runtime_id: "runtime", generation: u64::MAX,
        boot_id: "boot", home_identity: "home",
    });
    let fits = pinned_initialization_selector("owner", sample_pin("boot"));
    assert(over is GenerationExceedsBsonRange); // checks pinned_initialization_selector_rule with workspace_displacement_choices_client::check_pinned_initialization_selector in workspace_displacement_choices::oversized_generation_refuses_the_pin
    assert(fits matches PinnedInitialization::Selector(selector) && selector.status@ == "preparing"@);
    assert(fits matches PinnedInitialization::Selector(selector) && selector.op_kind@ == "create_workspace"@);
    assert(fits matches PinnedInitialization::Selector(selector) && selector.generation == 4);
}

pub fn check_pinned_pause_is_recorded() {
    proof {
        reveal_strlit("workspace");
        reveal_strlit("owner");
        reveal_strlit("sandbox");
        reveal_strlit("runtime");
        reveal_strlit("boot");
        reveal_strlit("home");
    }
    let claim = WorkspaceStopClaim { workspace: "workspace", owner: "owner", originating_fence: 3 };
    let pin = sample_pin("boot");
    let recorded = pinned_pause_is_recorded(
        RecordedPhysical::Pause(Some(pin)), Some(claim), claim, true, pin, pin,
    );
    let unread = pinned_pause_is_recorded(
        RecordedPhysical::Unreadable, Some(claim), claim, true, pin, pin,
    );
    let other = pinned_pause_is_recorded(
        RecordedPhysical::Other, Some(claim), claim, true, pin, pin,
    );
    assert(!unread); // checks pinned_pause_is_recorded_rule with workspace_displacement_choices_client::check_pinned_pause_is_recorded in workspace_displacement_choices::unreadable_stop_is_not_a_recorded_pause
    assert(recorded && !other);
}

pub fn check_claimed_effect_selector() {
    let over = claimed_effect_selector(
        "id", u64::MAX, "operation", "member", LeasePhase::Executing, 5, 8, 3,
    );
    let fence = claimed_effect_selector(
        "id", 3, "operation", "member", LeasePhase::FencingRollback, 5, 8, u64::MAX,
    );
    assert(over is RevisionExceedsBsonRange); // checks claimed_effect_selector_rule with workspace_displacement_choices_client::check_claimed_effect_selector in workspace_displacement_choices::revision_is_signed_before_the_fence
    assert(fence is FenceExceedsBsonRange);
}

pub fn check_range_refusal_text() {
    proof {
        reveal_strlit("stopped Runtime generation exceeds the BSON integer range");
        reveal_strlit("Workspace claim revision exceeds the BSON integer range");
        reveal_strlit("Workspace originating fence exceeds the BSON integer range");
    }
    let generation = range_refusal_text(BsonRangeField::StoppedRuntimeGeneration);
    let revision = range_refusal_text(BsonRangeField::WorkspaceClaimRevision);
    let fence = range_refusal_text(BsonRangeField::WorkspaceOriginatingFence);
    assert(generation@ == "stopped Runtime generation exceeds the BSON integer range"@); // checks range_refusal_text_rule with workspace_displacement_choices_client::check_range_refusal_text in workspace_displacement_choices::range_text_keeps_the_original_field
    assert(revision@ == "Workspace claim revision exceeds the BSON integer range"@);
    assert(fence@ == "Workspace originating fence exceeds the BSON integer range"@);
}

pub fn check_claimed_effect_failure() {
    let domain = claimed_effect_failure(StoredAdmissionFailure::Domain);
    let driver = claimed_effect_failure(StoredAdmissionFailure::Driver);
    let retry = claimed_effect_failure(StoredAdmissionFailure::Retry);
    assert(domain is Domain); // checks claimed_effect_failure_rule with workspace_displacement_choices_client::check_claimed_effect_failure in workspace_displacement_choices::driver_and_retry_are_unavailable
    assert(driver is Unavailable && retry is Unavailable);
}

pub fn check_observe_target_presence() {
    let foreign = observe_target_presence(
        "sandbox", "owner", "other", "owner", SandboxStatus::Active, true, "operation",
    );
    let retired = observe_target_presence(
        "sandbox", "owner", "sandbox", "owner", SandboxStatus::Retired, true, "operation",
    );
    let decode = observe_target_presence(
        "sandbox", "owner", "sandbox", "owner", SandboxStatus::Active, true, "operation",
    );
    let absent = observe_target_presence(
        "sandbox", "owner", "sandbox", "owner", SandboxStatus::Active, false, "operation",
    );
    assert(foreign is Conflict); // checks observe_target_presence_rule with workspace_displacement_choices_client::check_observe_target_presence in workspace_displacement_choices::foreign_parent_conflicts_before_decode
    assert(retired is Continue && decode is DecodeTarget && absent is Continue);
}

pub fn check_observe_decoded_target() {
    let same = observe_decoded_target(
        "sandbox", "owner", "sandbox", "owner", SandboxStatus::Active, "operation", "operation",
    );
    let other = observe_decoded_target(
        "sandbox", "owner", "sandbox", "owner", SandboxStatus::Active, "other", "operation",
    );
    assert(same is ReadCurrentTarget); // checks observe_decoded_target_rule with workspace_displacement_choices_client::check_observe_decoded_target in workspace_displacement_choices::only_the_saved_operation_continues
    assert(other is Conflict);
}

pub fn check_observe_current_target() {
    let ready = observe_current_target(CurrentRead::Ready);
    let absent = observe_current_target(CurrentRead::NotReady);
    let failed = observe_current_target(CurrentRead::Failed);
    assert(absent is CurrentAbsent); // checks observe_current_target_rule with workspace_displacement_choices_client::check_observe_current_target in workspace_displacement_choices::not_ready_is_an_absent_current_target
    assert(ready is DecodeCurrentDocument && failed is ReturnCurrentFailure);
}

pub fn check_observe_stop_shape() {
    let absent = observe_stop_shape(StopShape::Absent);
    let corrupt = observe_stop_shape(StopShape::NotDocument);
    let document = observe_stop_shape(StopShape::Document);
    assert(corrupt is CorruptStopDocument); // checks observe_stop_shape_rule with workspace_displacement_choices_client::check_observe_stop_shape in workspace_displacement_choices::non_document_stop_is_corrupt
    assert(absent is MissingStop && document is DecodeStop);
}

pub fn check_observe_stop_claim() {
    let claim = WorkspaceStopClaim { workspace: "workspace", owner: "owner", originating_fence: 3 };
    let other = WorkspaceStopClaim {
        workspace: claim.workspace,
        owner: claim.owner,
        originating_fence: 4,
    };
    let matched = observe_stop_claim(Some(claim), claim, true);
    let mismatched = observe_stop_claim(Some(claim), other, true);
    assert(mismatched is Conflict); // checks observe_stop_claim_rule with workspace_displacement_choices_client::check_observe_stop_claim in workspace_displacement_choices::stop_claim_uses_the_originating_fence
    assert(matched is DecodePhysical);
}

pub fn check_observe_physical_entry() {
    let missing = observe_physical_entry(PhysicalClass::Loss { member: None });
    let present = observe_physical_entry(PhysicalClass::Loss { member: Some("member") });
    let replacement = observe_physical_entry(PhysicalClass::Replacement);
    let pause = observe_physical_entry(PhysicalClass::Pause(None));
    assert(missing is ConflictBeforePod); // checks observe_physical_entry_rule with workspace_displacement_choices_client::check_observe_physical_entry in workspace_displacement_choices::missing_member_conflicts_before_the_pod
    assert(present is ReadLossPod && replacement is ReadReplacementPod && pause is UsePause);
}

pub fn check_observe_physical_followup() {
    let permit = observe_physical_followup(
        PhysicalPath::Loss, WorkspacePhysicalAction::CheckPermit, false,
    );
    let rechecked = observe_physical_followup(
        PhysicalPath::Loss, WorkspacePhysicalAction::CheckPermit, true,
    );
    let replacement = observe_physical_followup(
        PhysicalPath::Replacement, WorkspacePhysicalAction::CheckReplacement, false,
    );
    let crossed = observe_physical_followup(
        PhysicalPath::Replacement, WorkspacePhysicalAction::CheckPermit, false,
    );
    assert(permit is CheckPermit); // checks observe_physical_followup_rule with workspace_displacement_choices_client::check_observe_physical_followup in workspace_displacement_choices::permit_recheck_stays_on_the_loss_path
    assert(rechecked is Conflict && replacement is CheckReplacement && crossed is Conflict);
}

pub fn check_observe_displacement() {
    proof {
        reveal_strlit("sandbox");
        reveal_strlit("runtime");
        reveal_strlit("boot");
        reveal_strlit("other");
        reveal_strlit("home");
    }
    let pin = sample_pin("boot");
    let other = sample_pin("other");
    let settled = observe_displacement(pin, Some(other), Some(pin));
    let waiting = observe_displacement(pin, Some(other), None);
    let live = observe_displacement(pin, Some(pin), None);
    assert(settled is SettleInterrupted); // checks observe_displacement_rule with workspace_displacement_choices_client::check_observe_displacement in workspace_displacement_choices::decoded_target_settles_only_the_same_pin
    assert(waiting is WaitForStop && live is Continue);
}

}
