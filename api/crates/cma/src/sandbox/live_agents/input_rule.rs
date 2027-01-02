#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("input_rule_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct InputOwner<'a> {
    pub agent: &'a str,
    pub instance: &'a str,
    pub epoch: u64,
    pub protocol: u32,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct InputRequest<'a> {
    pub conversation: &'a str,
    pub generation: u64,
    pub owner: Option<InputOwner<'a>>,
    pub fence: Option<u64>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct InputObservation<'a> {
    pub conversation: &'a str,
    pub generation: u64,
    pub owner: Option<InputOwner<'a>>,
    pub owner_current: Option<bool>,
    pub published: bool,
    pub recorder_running: bool,
    pub sender_open: bool,
    pub fence: u64,
    pub watermark: Option<(u64, u64, bool)>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum InputStatus {
    Missing,
    WrongGeneration,
    WrongOwner,
    Unpublished,
    WrongConversation,
    CheckOwner,
    ExpiredOwner,
    WrongFence,
    ClosedAtWrongFence,
    ClosedAtOlderFence,
    RecorderEnded,
    SenderClosed,
    Usable,
}

/// Use only the exact published Agent input with current custody, a running
/// recorder and an open sender. When a verified fence is requested, require
/// the same nonzero fence on the attachment and its unfenced watermark.
#[cfg_attr(verus_keep_ghost, verus_spec(status =>
    ensures usable_input_rule(request, observed, status)
))]
pub fn usable_input(request: &InputRequest<'_>, observed: &InputObservation<'_>) -> InputStatus {
    if request.generation != observed.generation {
        return InputStatus::WrongGeneration;
    }
    if let Some(expected) = &request.owner {
        match &observed.owner {
            Some(bound)
                if expected.agent == bound.agent
                    && expected.instance == bound.instance
                    && expected.epoch == bound.epoch
                    && expected.protocol == bound.protocol => {}
            _ => return InputStatus::WrongOwner,
        }
        if !observed.recorder_running {
            return InputStatus::RecorderEnded;
        }
    }
    if !observed.published {
        return InputStatus::Unpublished;
    }
    if request.conversation != observed.conversation {
        return InputStatus::WrongConversation;
    }
    match observed.owner_current {
        None => return InputStatus::CheckOwner,
        Some(false) => return InputStatus::ExpiredOwner,
        Some(true) => {}
    }
    if let Some(fence) = request.fence {
        let matching_watermark = match observed.watermark {
            Some((generation, current, fenced)) => {
                generation == request.generation && current == fence && !fenced
            }
            None => false,
        };
        if fence == 0 || request.generation == 0 || observed.fence != fence || !matching_watermark {
            return if observed.recorder_running && !observed.sender_open {
                if matches!(observed.watermark, Some((generation, current, fenced))
                    if generation == request.generation && generation > 0
                    && fence > observed.fence && current <= fence
                    && (!fenced || current < fence))
                {
                    InputStatus::ClosedAtOlderFence
                } else {
                    InputStatus::ClosedAtWrongFence
                }
            } else {
                InputStatus::WrongFence
            };
        }
    }
    if !observed.recorder_running {
        return InputStatus::RecorderEnded;
    }
    if !observed.sender_open {
        return InputStatus::SenderClosed;
    }
    InputStatus::Usable
}

/// Rule — Return the observed recorder nonce for a closed sender, preserving absence. Every other status returns no nonce.
#[cfg_attr(verus_keep_ghost, verus_spec(nonce =>
    ensures closed_input_recorder_nonce_rule(status, observed, nonce)
))]
pub fn closed_input_recorder_nonce(status: InputStatus, observed: Option<u64>) -> Option<u64> {
    match status {
        InputStatus::SenderClosed => observed,
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RetainedInputAction {
    Reuse,
    KeepRecording,
    Replace,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RetainedInputRead {
    Snapshot(Option<u64>),
    NativeProof,
}

/// Keep an exact live recorder when its closed input was discovered after
/// the durable read, or that read proved an active turn without its queued
/// control. A strictly newer secured capacity activation may seek native proof.
#[cfg_attr(verus_keep_ghost, verus_spec(action =>
    ensures retained_input_action_rule(input, recorder, read, active_turn, control_turn, action)
))]
pub fn retained_input_action(
    input: InputStatus,
    recorder: Option<u64>,
    read: RetainedInputRead,
    active_turn: Option<u64>,
    control_turn: Option<u64>,
) -> RetainedInputAction {
    if matches!(read, RetainedInputRead::NativeProof)
        && matches!(input, InputStatus::ClosedAtOlderFence)
    {
        return RetainedInputAction::Replace;
    }
    let closed_after_read = match read {
        RetainedInputRead::Snapshot(earlier) => recorder.is_none() || earlier != recorder,
        RetainedInputRead::NativeProof => false,
    };
    match input {
        InputStatus::Usable => RetainedInputAction::Reuse,
        InputStatus::SenderClosed
        | InputStatus::ClosedAtWrongFence
        | InputStatus::ClosedAtOlderFence => {
            if closed_after_read
                || (active_turn.is_some()
                    && (!matches!(input, InputStatus::SenderClosed) || active_turn != control_turn))
            {
                RetainedInputAction::KeepRecording
            } else {
                RetainedInputAction::Replace
            }
        }
        _ => RetainedInputAction::Replace,
    }
}

/// Keep an existing staged or published recording only when reuse was
/// requested, custody matches, its recorder is running and its sender remains open.
#[cfg_attr(verus_keep_ghost, verus_spec(reuse =>
    ensures reuse_recording_rule(allowed, same_owner, recorder_running, sender_open, reuse)
))]
pub fn can_reuse_recording(
    allowed: bool,
    same_owner: bool,
    recorder_running: bool,
    sender_open: bool,
) -> bool {
    allowed && same_owner && recorder_running && sender_open
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const RETAINED_REPEAT_INTERVAL_MS: u64 = 5_000;

/// Pace a repeat open only for the same published conversation, generation,
/// fence and owner, during the first five seconds and with no active turn.
#[cfg_attr(verus_keep_ghost, verus_spec(wait =>
    ensures retained_repeat_open_rule(request, published, elapsed_ms, active_turn, wait)
))]
pub fn retained_repeat_open(
    request: InputRequest<'_>,
    published: InputRequest<'_>,
    elapsed_ms: u128,
    active_turn: Option<u64>,
) -> Option<u64> {
    if active_turn.is_some() || elapsed_ms >= RETAINED_REPEAT_INTERVAL_MS as u128 {
        return None;
    }
    if request.conversation != published.conversation
        || request.generation != published.generation
        || request.fence != published.fence
    {
        return None;
    }
    match (request.owner, published.owner) {
        (Some(owner), Some(previous))
            if owner.agent == previous.agent
                && owner.instance == previous.instance
                && owner.epoch == previous.epoch
                && owner.protocol == previous.protocol =>
        {
            Some(RETAINED_REPEAT_INTERVAL_MS - elapsed_ms as u64)
        }
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ControlApprovalLocator<'a> {
    pub approval_id: &'a str,
    pub session: &'a str,
    pub digest: &'a str,
    pub version: u8,
    pub expected_version: u8,
    pub call_valid: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ControlHandoffKind<'a> {
    Interrupt,
    Answer {
        approval_id: &'a str,
        pending: Option<ControlApprovalLocator<'a>>,
    },
}

/// Rejoin only the journal of the exact turn targeted by the queued control.
/// An answer also requires its original pending approval and locator.
#[cfg_attr(verus_keep_ghost, verus_spec(permits =>
    ensures active_control_handoff_rule(turn, target, conversation, journal_conversation, cursor, waiting_approval, control, permits)
))]
pub fn active_control_handoff(
    turn: u64,
    target: Option<u64>,
    conversation: &str,
    journal_conversation: &str,
    cursor: u64,
    waiting_approval: bool,
    control: ControlHandoffKind<'_>,
) -> bool {
    if turn == 0 || target != Some(turn) || conversation != journal_conversation {
        return false;
    }
    match control {
        ControlHandoffKind::Interrupt => true,
        ControlHandoffKind::Answer {
            approval_id,
            pending,
        } => match pending {
            Some(locator) => {
                waiting_approval
                    && cursor > 0
                    && locator.approval_id == approval_id
                    && locator.session == conversation
                    && locator.digest == approval_id
                    && locator.version == locator.expected_version
                    && locator.call_valid
            }
            None => false,
        },
    }
}

/// Apply a scoped owner token only to the Agent it names.
#[cfg_attr(verus_keep_ghost, verus_spec(applies =>
    ensures scoped_owner_rule(scoped_agent, target_agent, applies)
))]
pub fn scoped_owner_applies(scoped_agent: &str, target_agent: &str) -> bool {
    scoped_agent == target_agent
}

/// Only an eligible, undispatched command under the same personal owner can open input.
#[cfg_attr(verus_keep_ghost, verus_spec(eligible =>
    ensures control_command_eligibility_rule(agent, command_agent, owner, command_owner, queued, dispatched, expired, eligible)
))]
pub fn control_command_eligible(
    agent: &str,
    command_agent: &str,
    owner: &str,
    command_owner: Option<&str>,
    queued: bool,
    dispatched: bool,
    expired: bool,
) -> bool {
    agent == command_agent && command_owner == Some(owner) && queued && !dispatched && !expired
}

/// A new durable read may advance the journal of the same control and prompt.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures retained_control_progress_rule(turn, current_turn, fingerprint, current_fingerprint, approval, current_approval, original, current, valid)
))]
pub fn retained_control_progress(
    turn: u64,
    current_turn: u64,
    fingerprint: &str,
    current_fingerprint: &str,
    approval: Option<(&str, &str)>,
    current_approval: Option<(&str, &str)>,
    original: (Option<&str>, u64, Option<&str>),
    current: (Option<&str>, u64, Option<&str>),
) -> bool {
    turn == current_turn
        && fingerprint == current_fingerprint
        && approval == current_approval
        && original.1 <= current.1
        && (original.0.is_none() || original.0 == current.0)
        && (original.1 != current.1 || original.2 == current.2)
}

/// An empty journal can start from the current attachment only.
#[cfg_attr(verus_keep_ghost, verus_spec(matches =>
    ensures initial_control_attachment_rule(generation, attachment_generation, conversation, attachment_conversation, matches)
))]
pub fn initial_control_attachment_matches(
    generation: Option<u64>,
    attachment_generation: u64,
    conversation: &str,
    attachment_conversation: &str,
) -> bool {
    generation == Some(attachment_generation) && conversation == attachment_conversation
}
