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
                InputStatus::ClosedAtWrongFence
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
/// the durable read, or that read proved an active turn. Reuse a usable input.
#[cfg_attr(verus_keep_ghost, verus_spec(action =>
    ensures retained_input_action_rule(input, recorder, read, active_turn, action)
))]
pub fn retained_input_action(
    input: InputStatus,
    recorder: Option<u64>,
    read: RetainedInputRead,
    active_turn: Option<u64>,
) -> RetainedInputAction {
    let closed_after_read = match read {
        RetainedInputRead::Snapshot(earlier) => recorder.is_none() || earlier != recorder,
        RetainedInputRead::NativeProof => false,
    };
    match input {
        InputStatus::Usable => RetainedInputAction::Reuse,
        InputStatus::SenderClosed | InputStatus::ClosedAtWrongFence => {
            if closed_after_read || active_turn.is_some() {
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
