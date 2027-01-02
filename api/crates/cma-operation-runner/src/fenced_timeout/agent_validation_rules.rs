//! Validate retained Agent settings, operations and queued messages.

use cma_runtime_wire::{
    provider_finality, runtime_ledger_maintenance::valid_sha256, valid_owner_text,
};
use cma_types::nonblank;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("agent_validation_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
const MODEL_LIMIT: usize = 256;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const SYSTEM_PROMPT_LIMIT: usize = 32 * 1024;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const FAILURE_CODE_LIMIT: usize = 128;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const FAILURE_DETAIL_LIMIT: usize = 4 * 1024;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const GUIDANCE_LIMIT: usize = 16 * 1024;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const PREVIOUS_GUIDANCE_LIMIT: usize = 8;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const WORKING_DIRECTORY_LIMIT: usize = 4096;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const APPROVAL_ID_LIMIT: usize = 512;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const SERVICE_ORIGIN_LIMIT: usize = 2048;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const QUEUED_MESSAGE_CONTENT_LIMIT: usize = 256 * 1024;

// The slice length carries the exact UTF-8 byte bound in the proof.
#[allow(clippy::needless_as_bytes)]
#[cfg_attr(verus_keep_ghost, verus_spec(length => ensures length == value.spec_bytes().len()))]
fn utf8_len(value: &str) -> usize {
    value.as_bytes().len()
}

#[cfg_attr(verus_keep_ghost, verus_spec(trimmed => ensures trimmed <==> no_edge_whitespace(value@)))]
fn edge_trimmed(value: &str) -> bool {
    let mut scalars = value.chars();
    match scalars.next() {
        None => true,
        Some(first) => {
            !first.is_whitespace() && !scalars.next_back().unwrap_or(first).is_whitespace()
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(found => ensures found <==> has_nul(value)))]
fn contains_nul(value: &str) -> bool {
    value.chars().any(
        #[cfg_attr(verus_keep_ghost, verus_spec(found: bool => ensures found == (scalar == '\0')))]
        |scalar: char| scalar == '\0',
    )
}

#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures accepted <==> guidance_valid(value)))]
fn valid_guidance(value: &str) -> bool {
    !value.is_empty() && utf8_len(value) <= GUIDANCE_LIMIT && !contains_nul(value)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsRefusal {
    Model,
    SystemPrompt,
}

// Rule — A bad model wins over a bad prompt and an absent prompt is allowed.
#[cfg_attr(verus_keep_ghost, verus_spec(refusal =>
    ensures agent_settings_refusal_result(model, prompt, refusal),
))]
pub fn agent_settings_refusal(model: &str, prompt: Option<&str>) -> Option<SettingsRefusal> {
    if utf8_len(model) > MODEL_LIMIT || !provider_finality::identifier(model) {
        return Some(SettingsRefusal::Model);
    }
    if let Some(prompt) = prompt {
        if utf8_len(prompt) > SYSTEM_PROMPT_LIMIT || contains_nul(prompt) {
            return Some(SettingsRefusal::SystemPrompt);
        }
    }
    None
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum FailureCheck<'a> {
    Text { code: &'a str, detail: &'a str },
    Time(Option<u64>),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailureStep {
    ReadTime,
    Accept,
    Refuse,
}

// Rule — Read the failure timestamp only after the retained code and detail qualify.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures agent_operation_failure_result(check, step)))]
pub fn agent_operation_failure_step(check: FailureCheck<'_>) -> FailureStep {
    match check {
        FailureCheck::Text { code, detail } => {
            if nonblank(code)
                && utf8_len(code) <= FAILURE_CODE_LIMIT
                && nonblank(detail)
                && utf8_len(detail) <= FAILURE_DETAIL_LIMIT
            {
                FailureStep::ReadTime
            } else {
                FailureStep::Refuse
            }
        }
        FailureCheck::Time(Some(_)) => FailureStep::Accept,
        FailureCheck::Time(None) => FailureStep::Refuse,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ServiceOrigin<'a> {
    pub scheme: &'a str,
    pub host: Option<&'a str>,
    pub username: &'a str,
    pub password: Option<&'a str>,
    pub path: &'a str,
    pub query: Option<&'a str>,
    pub fragment: Option<&'a str>,
}

// Rule — A stored service origin must decode to a bare HTTPS origin.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures agent_service_origin_matches(raw, parsed, accepted),
))]
pub fn agent_service_origin_valid(raw: &str, parsed: Option<ServiceOrigin<'_>>) -> bool {
    let Some(url) = parsed else { return false };
    #[cfg(verus_keep_ghost)]
    proof! { reveal_strlit("https"); reveal_strlit("/"); }
    url.scheme == "https"
        && url.host.is_some()
        && url.username.is_empty()
        && url.password.is_none()
        && url.path == "/"
        && url.query.is_none()
        && url.fragment.is_none()
        && utf8_len(raw) <= SERVICE_ORIGIN_LIMIT
        && edge_trimmed(raw)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum IntentCheck<'a> {
    Refresh {
        revision: u64,
        origin: Option<&'a str>,
    },
    RefreshOrigin(bool),
    RefreshContent {
        receipt: &'a str,
        guidance: &'a str,
        prior: &'a [String],
    },
    RefreshSettings {
        valid: bool,
        directory: Option<&'a str>,
    },
    UpdateSettings {
        valid: bool,
        has_previous: bool,
    },
    PreviousSettings(bool),
    Payload(&'a str),
    Interrupt,
    Approval(&'a str),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IntentStep<'a> {
    ReadOrigin(&'a str),
    CheckRefreshContent,
    ValidateRefreshSettings,
    ValidatePreviousSettings,
    Accept,
    Refuse,
}

// Rule — Validate the exact intent before the operation header, preserving the original nested settings order.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures agent_operation_intent_result(check, step)))]
pub fn agent_operation_intent_step(check: IntentCheck<'_>) -> IntentStep<'_> {
    use IntentStep::*;
    match check {
        IntentCheck::Refresh { revision: 0, .. } => Refuse,
        IntentCheck::Refresh {
            origin: Some(origin),
            ..
        } => ReadOrigin(origin),
        IntentCheck::Refresh { origin: None, .. } => CheckRefreshContent,
        IntentCheck::RefreshOrigin(valid) => {
            if valid {
                CheckRefreshContent
            } else {
                Refuse
            }
        }
        IntentCheck::RefreshContent {
            receipt,
            guidance,
            prior,
        } => {
            if !valid_sha256(receipt)
                || !valid_guidance(guidance)
                || prior.len() > PREVIOUS_GUIDANCE_LIMIT
            {
                return Refuse;
            }
            let mut index = 0;
            #[cfg_attr(verus_keep_ghost, verus_spec(
                invariant
                    check == (IntentCheck::RefreshContent { receipt, guidance, prior }),
                    receipt_digest(receipt), guidance_valid(guidance),
                    prior.len() <= PREVIOUS_GUIDANCE_LIMIT,
                    index <= prior.len(),
                    forall |i: int| 0 <= i < index ==> guidance_text_valid((#[trigger] prior@[i])@),
                decreases prior.len() - index,
            ))]
            while index < prior.len() {
                if !valid_guidance(prior[index].as_str()) {
                    #[cfg(verus_keep_ghost)]
                    proof! {
                        assert(!guidance_text_valid(prior@[index as int]@));
                        assert(exists |i: int| 0 <= i < prior@.len()
                            && !guidance_text_valid((#[trigger] prior@[i])@));
                    }
                    return Refuse;
                }
                index += 1;
            }
            ValidateRefreshSettings
        }
        IntentCheck::RefreshSettings { valid, directory } => {
            if !valid {
                return Refuse;
            }
            if let Some(value) = directory {
                let bytes = value.as_bytes();
                if bytes.is_empty()
                    || bytes[0] != b'/'
                    || bytes.len() > WORKING_DIRECTORY_LIMIT
                    || contains_nul(value)
                {
                    return Refuse;
                }
            }
            Accept
        }
        IntentCheck::UpdateSettings { valid: false, .. } => Refuse,
        IntentCheck::UpdateSettings {
            has_previous: true, ..
        } => ValidatePreviousSettings,
        IntentCheck::UpdateSettings {
            has_previous: false,
            ..
        } => Accept,
        IntentCheck::PreviousSettings(valid) => {
            if valid {
                Accept
            } else {
                Refuse
            }
        }
        IntentCheck::Payload(digest) => {
            if valid_sha256(digest) {
                Accept
            } else {
                Refuse
            }
        }
        IntentCheck::Interrupt => Accept,
        IntentCheck::Approval(id) => {
            if valid_owner_text(id, APPROVAL_ID_LIMIT) {
                Accept
            } else {
                Refuse
            }
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum Delivery {
    DispatchFenced,
    WriteConfirmed,
    ExecutionObserved,
    PreWriteFailed,
    RecoveryRequired,
    RuntimeLost,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum RecordCheck {
    Coordinates {
        sequence: u64,
        generation: u64,
        turn: u64,
    },
    Dispatch(Option<u64>),
    Write(Option<Option<u64>>),
    Execution(Option<Option<u64>>),
    Failed(Option<Option<u64>>),
    Failure(Option<bool>),
    Delivery {
        state: Delivery,
        written: bool,
        observed: bool,
        failed: bool,
        failure: bool,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecordStep {
    ReadDispatch,
    ReadWrite,
    ReadExecution,
    ReadFailed,
    ValidateFailure,
    CheckDelivery,
    Accept,
    RefuseRecord,
    RefuseDelivery,
}

// Rule — Refuse a malformed operation header before inspecting its delivery shape.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures agent_operation_record_result(check, step)))]
pub fn agent_operation_record_step(check: RecordCheck) -> RecordStep {
    use RecordStep::*;
    match check {
        RecordCheck::Coordinates {
            sequence,
            generation,
            turn,
        } => {
            if sequence > 0 && generation > 0 && turn > 0 {
                ReadDispatch
            } else {
                RefuseRecord
            }
        }
        RecordCheck::Dispatch(Some(_)) => ReadWrite,
        RecordCheck::Write(None | Some(Some(_))) => ReadExecution,
        RecordCheck::Execution(None | Some(Some(_))) => ReadFailed,
        RecordCheck::Failed(None | Some(Some(_))) => ValidateFailure,
        RecordCheck::Failure(None | Some(true)) => CheckDelivery,
        RecordCheck::Delivery {
            state,
            written,
            observed,
            failed,
            failure,
        } => {
            let evidence = (written, observed, failed, failure);
            let valid = match state {
                Delivery::DispatchFenced => matches!(evidence, (false, false, false, false)),
                Delivery::WriteConfirmed => matches!(evidence, (true, false, false, false)),
                Delivery::ExecutionObserved => matches!(evidence, (_, true, false, false)),
                Delivery::PreWriteFailed => matches!(evidence, (false, false, true, true)),
                Delivery::RecoveryRequired | Delivery::RuntimeLost => {
                    matches!(evidence, (_, false, true, true))
                }
            };
            if valid {
                Accept
            } else {
                RefuseDelivery
            }
        }
        _ => RefuseRecord,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum MessageState {
    Queued,
    DispatchFenced,
    Delivered,
    RecoveryRequired,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum QueuedMessageCheck<'a> {
    Header {
        sequence: u64,
        content: &'a str,
    },
    Digest {
        stored: &'a str,
        computed: &'a str,
    },
    Admission {
        parsed: Option<u64>,
        has_fence: bool,
    },
    Fence(Option<u64>),
    Shape {
        state: MessageState,
        has_fence: bool,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QueuedMessageStep {
    ReadDigest,
    ReadAdmission,
    ReadFence,
    CheckShape,
    Accept,
    Refuse,
}

// Rule — Validate the retained message and its exact digest before interpreting the dispatch fence.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures queued_agent_message_result(check, step)))]
pub fn queued_agent_message_step(check: QueuedMessageCheck<'_>) -> QueuedMessageStep {
    use QueuedMessageStep::*;
    match check {
        QueuedMessageCheck::Header { sequence, content } => {
            if sequence > 0
                && nonblank(content)
                && utf8_len(content) <= QUEUED_MESSAGE_CONTENT_LIMIT
            {
                ReadDigest
            } else {
                Refuse
            }
        }
        QueuedMessageCheck::Digest { stored, computed } => {
            if stored == computed {
                ReadAdmission
            } else {
                Refuse
            }
        }
        QueuedMessageCheck::Admission {
            parsed: Some(_),
            has_fence: true,
        } => ReadFence,
        QueuedMessageCheck::Admission {
            parsed: Some(_),
            has_fence: false,
        }
        | QueuedMessageCheck::Fence(Some(_)) => CheckShape,
        QueuedMessageCheck::Shape { state, has_fence } => {
            if matches!(state, MessageState::Queued) != has_fence {
                Accept
            } else {
                Refuse
            }
        }
        _ => Refuse,
    }
}
