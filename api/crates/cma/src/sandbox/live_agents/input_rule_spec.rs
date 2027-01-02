verus! {
pub open spec fn usable_input_rule(
    request: &InputRequest<'_>,
    observed: &InputObservation<'_>,
    status: InputStatus,
) -> bool {
    let same_owner = request.owner is None || (observed.owner is Some
        && request.owner->Some_0.agent@ =~= observed.owner->Some_0.agent@
        && request.owner->Some_0.instance@ =~= observed.owner->Some_0.instance@
        && request.owner->Some_0.epoch == observed.owner->Some_0.epoch
        && request.owner->Some_0.protocol == observed.owner->Some_0.protocol);
    let fence_current = request.fence is None || (request.fence->Some_0 > 0
        && request.generation > 0 && observed.fence == request.fence->Some_0
        && observed.watermark is Some
        && observed.watermark->Some_0 == (request.generation, request.fence->Some_0, false));
    status == if request.generation != observed.generation {
        InputStatus::WrongGeneration
    } else if !same_owner {
        InputStatus::WrongOwner
    } else if request.owner is Some && !observed.recorder_running {
        InputStatus::RecorderEnded
    } else if !observed.published {
        InputStatus::Unpublished
    } else if !(request.conversation@ =~= observed.conversation@) {
        InputStatus::WrongConversation
    } else if observed.owner_current is None {
        InputStatus::CheckOwner
    } else if observed.owner_current == Some(false) {
        InputStatus::ExpiredOwner
    } else if !fence_current {
        if observed.recorder_running && !observed.sender_open {
            if request.fence is Some && observed.watermark is Some
                && observed.watermark->Some_0.0 == request.generation > 0
                && observed.fence < request.fence->Some_0
                && observed.watermark->Some_0.1 <= request.fence->Some_0
                && (!observed.watermark->Some_0.2 || observed.watermark->Some_0.1 < request.fence->Some_0)
            {
                InputStatus::ClosedAtOlderFence
            } else {
                InputStatus::ClosedAtWrongFence
            }
        } else {
            InputStatus::WrongFence
        }
    } else if !observed.recorder_running {
        InputStatus::RecorderEnded
    } else if !observed.sender_open {
        InputStatus::SenderClosed
    } else {
        InputStatus::Usable
    }
}

pub open spec fn closed_input_recorder_nonce_rule(
    status: InputStatus, observed: Option<u64>, nonce: Option<u64>,
) -> bool {
    if status is SenderClosed {
        nonce == observed
    } else {
        nonce is None
    }
}

pub open spec fn retained_input_action_rule(
    input: InputStatus,
    recorder: Option<u64>,
    read: RetainedInputRead,
    active_turn: Option<u64>,
    control_turn: Option<u64>,
    action: RetainedInputAction,
) -> bool {
    let late_close = match read {
        RetainedInputRead::Snapshot(earlier) => recorder is None || earlier != recorder,
        RetainedInputRead::NativeProof => false,
    };
    &&& (action is Reuse) <==> (input is Usable)
    &&& (action is KeepRecording) <==> ((input is SenderClosed || input is ClosedAtWrongFence
        || (input is ClosedAtOlderFence && read is Snapshot))
        && (late_close || (active_turn is Some && (!(input is SenderClosed) || active_turn != control_turn))))
}

pub open spec fn reuse_recording_rule(allowed: bool, same_owner: bool, recorder_running: bool, sender_open: bool, reuse: bool) -> bool {
    reuse == (allowed && same_owner && recorder_running && sender_open)
}

pub open spec fn retained_repeat_open_rule(
    request: InputRequest<'_>,
    published: InputRequest<'_>,
    elapsed_ms: u128,
    active_turn: Option<u64>,
    wait: Option<u64>,
) -> bool {
    let same_owner = request.owner is Some && published.owner is Some
        && request.owner->Some_0.agent@ =~= published.owner->Some_0.agent@
        && request.owner->Some_0.instance@ =~= published.owner->Some_0.instance@
        && request.owner->Some_0.epoch == published.owner->Some_0.epoch
        && request.owner->Some_0.protocol == published.owner->Some_0.protocol;
    let same_attachment = request.conversation@ =~= published.conversation@
        && request.generation == published.generation && request.fence == published.fence;
    let waiting = active_turn is None && elapsed_ms < RETAINED_REPEAT_INTERVAL_MS && same_owner && same_attachment;
    &&& (wait is Some) <==> waiting
    &&& wait is Some ==> wait->Some_0 == RETAINED_REPEAT_INTERVAL_MS - elapsed_ms
}

pub open spec fn active_control_handoff_rule(
    turn: u64,
    target: Option<u64>,
    conversation: &str,
    journal_conversation: &str,
    cursor: u64,
    waiting_approval: bool,
    control: ControlHandoffKind<'_>,
    permits: bool,
) -> bool {
    let for_active = turn > 0 && target == Some(turn)
        && conversation@ =~= journal_conversation@;
    let control_matches = match control {
        ControlHandoffKind::Interrupt => true,
        ControlHandoffKind::Answer { approval_id, pending } => match pending {
            None => false,
            Some(locator) => waiting_approval && cursor > 0 && locator.approval_id@ =~= approval_id@
                && locator.session@ =~= conversation@ && locator.digest@ =~= approval_id@
                && locator.version == locator.expected_version && locator.call_valid,
        },
    };
    permits == (for_active && control_matches)
}
pub open spec fn scoped_owner_rule(scoped_agent: &str, target_agent: &str, applies: bool) -> bool {
    applies <==> (scoped_agent@ =~= target_agent@)
}

pub open spec fn optional_text_matches(a: Option<&str>, b: Option<&str>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => a@ =~= b@,
        _ => false,
    }
}

pub open spec fn control_command_eligibility_rule(
    agent: &str, command_agent: &str, owner: &str, command_owner: Option<&str>,
    queued: bool, dispatched: bool, expired: bool, eligible: bool,
) -> bool {
    eligible == (agent@ =~= command_agent@ && optional_text_matches(command_owner, Some(owner))
        && queued && !dispatched && !expired)
}

pub open spec fn retained_control_progress_rule(
    turn: u64, current_turn: u64,
    fingerprint: &str, current_fingerprint: &str,
    approval: Option<(&str, &str)>, current_approval: Option<(&str, &str)>,
    original: (Option<&str>, u64, Option<&str>), current: (Option<&str>, u64, Option<&str>), valid: bool,
) -> bool {
    let same_approval = match (approval, current_approval) {
        (None, None) => true,
        (Some((id, locator)), Some((other, changed))) => id@ =~= other@ && locator@ =~= changed@,
        _ => false,
    };
    valid == (turn == current_turn && fingerprint@ =~= current_fingerprint@ && same_approval
        && original.1 <= current.1
        && (original.0 is None || optional_text_matches(original.0, current.0))
        && (original.1 != current.1 || optional_text_matches(original.2, current.2)))
}

pub open spec fn initial_control_attachment_rule(
    generation: Option<u64>, attachment_generation: u64,
    conversation: &str, attachment_conversation: &str, matches: bool,
) -> bool {
    matches == (generation == Some(attachment_generation) && conversation@ =~= attachment_conversation@)
}
}
