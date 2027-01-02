//! Pure decisions over ACP settings and retained-instructions evidence.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("acp_settings_rules_spec.rs");

// Rule — A model ID occupies 1–256 UTF-8 bytes, with no Unicode control or edge whitespace.
#[allow(clippy::needless_as_bytes)]
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures acp_model_id_rule(model, allowed)))]
pub fn model_id_allowed(model: &str) -> bool {
    if model.as_bytes().is_empty() || model.as_bytes().len() > 256 {
        return false;
    }
    let mut scalars = model.chars();
    let Some(first) = scalars.next() else {
        return false;
    };
    let last = scalars.next_back().unwrap_or(first);
    if first.is_whitespace() || last.is_whitespace() {
        return false;
    }
    // Rust char::is_control classifies Unicode General_Category=Cc (C0 and C1).
    !model.chars().any(
        #[cfg_attr(verus_keep_ghost, verus_spec(control: bool => ensures control == control_scalar(scalar)))]
        |scalar: char| scalar <= '\u{1f}' || ('\u{7f}'..='\u{9f}').contains(&scalar),
    )
}

pub type EffortOption<'a> = (Option<&'a str>, Option<&'a str>);

// Rule — Confirm only when one actual option contains the effort ID and the requested current value.
// The JSON caller maps a finite slice through a read-only field projection.
#[cfg_attr(verus_keep_ghost, verus_spec(confirmed =>
    requires options.obeys_prophetic_iter_laws(),
    ensures acp_effort_ack_rule(options, requested, confirmed),
))]
pub fn effort_acknowledged<'a>(
    options: impl Iterator<Item = EffortOption<'a>>,
    requested: &str,
) -> bool {
    let mut options = options;
    options.any(
        #[cfg_attr(verus_keep_ghost, verus_spec(matched: bool => ensures matched == effort_option_matches(option, requested)))]
        |option: EffortOption<'a>| match option {
            (Some(id), Some(value)) => id == "reasoning_effort" && value == requested,
            _ => false,
        },
    )
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ModelObservation {
    Acknowledged,
    Rejected,
    Failed,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ModelReply {
    SetEffort,
    Unsupported,
    Propagate,
}

// Rule — Only acknowledged model writes advance. A provider refusal is unsupported and every other failure keeps its category.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures acp_model_reply_rule(observed, action)))]
pub fn model_reply(observed: ModelObservation) -> ModelReply {
    match observed {
        ModelObservation::Acknowledged => ModelReply::SetEffort,
        ModelObservation::Rejected => ModelReply::Unsupported,
        ModelObservation::Failed => ModelReply::Propagate,
    }
}

// Rule — Query support only for an instruction payload of at most 32768 bytes with no NUL.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures acp_instruction_payload_rule(bytes, allowed)))]
pub fn instruction_payload_allowed(bytes: &[u8]) -> bool {
    if bytes.len() > 32 * 1024 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= bytes.len(), bytes.len() <= 32768,
            forall|i: int| 0 <= i < index ==> #[trigger] bytes@[i] != 0,
        decreases bytes.len() - index,
    ))]
    while index < bytes.len() {
        if bytes[index] == 0 {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum InstructionSupport {
    Supported,
    Unsupported,
}

// Rule — The runtime must give a positive answer before applying instructions.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures acp_instruction_support_rule(supported, action)))]
pub fn instruction_support(supported: bool) -> InstructionSupport {
    if supported {
        InstructionSupport::Supported
    } else {
        InstructionSupport::Unsupported
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const LEGACY_INSTRUCTIONS_PREFIX: &[u8; 24] = b"cma/agent-instructions: ";

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum InstructionRefusal<'a> {
    Rejected(&'a str),
    Other,
}

// Rule — Inspect a rejected reply for legacy recovery only under the exact instruction method prefix.
#[cfg_attr(verus_keep_ghost, verus_spec(checked => ensures acp_instruction_error_prefix_rule(refusal, checked)))]
pub fn instruction_error_prefix(refusal: InstructionRefusal<'_>) -> Option<&str> {
    match refusal {
        InstructionRefusal::Rejected(detail) if instruction_prefix_matches(detail.as_bytes()) => {
            Some(detail)
        }
        InstructionRefusal::Rejected(_) => None,
        InstructionRefusal::Other => None,
    }
}

// Rule — The legacy method prefix must match every byte at the beginning of the detail.
#[cfg_attr(verus_keep_ghost, verus_spec(matched => ensures acp_instruction_prefix_bytes_rule(bytes, matched)))]
pub fn instruction_prefix_matches(bytes: &[u8]) -> bool {
    let prefix = LEGACY_INSTRUCTIONS_PREFIX;
    if bytes.len() < prefix.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= prefix.len(), prefix@ == b"cma/agent-instructions: "@,
            prefix.len() <= bytes.len(),
            forall|i: int| 0 <= i < index ==> #[trigger] bytes@[i] == prefix@[i],
        decreases prefix.len() - index,
    ))]
    while index < prefix.len() {
        if bytes[index] != prefix[index] {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(bytes@.take(prefix@.len() as int)[index as int] == bytes@[index as int]);
                assert(bytes@.take(prefix@.len() as int) != prefix@);
            }
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct InstructionError<'a> {
    pub fields: Option<usize>,
    pub code: Option<i64>,
    pub message: Option<&'a str>,
    pub data_fields: Option<usize>,
    pub details: Option<&'a str>,
}

// Rule — Only the exact three-field JSON-RPC internal error and exact legacy details permit one replay.
#[cfg_attr(verus_keep_ghost, verus_spec(reload => ensures acp_legacy_instruction_error_rule(error, reload)))]
pub fn legacy_instruction_error(error: InstructionError<'_>) -> bool {
    let (Some(message), Some(details)) = (error.message, error.details) else {
        return false;
    };
    error.fields == Some(3)
        && error.code == Some(-32603)
        && error.data_fields == Some(1)
        && message == "Internal error"
        && details == "Cannot read properties of undefined (reading 'replace')"
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct InstructionAck<'a> {
    pub applied: Option<bool>,
    pub session: Option<&'a str>,
    pub digest: Option<&'a str>,
}

// Rule — Applied instructions require a positive acknowledgement for the exact session and digest.
#[cfg_attr(verus_keep_ghost, verus_spec(confirmed => ensures acp_instruction_ack_rule(reply, session, digest, confirmed)))]
pub fn instruction_acknowledged(reply: InstructionAck<'_>, session: &str, digest: &str) -> bool {
    match (reply.session, reply.digest) {
        (Some(observed_session), Some(observed_digest)) => {
            reply.applied == Some(true) && observed_session == session && observed_digest == digest
        }
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum JsonPoolFailure<E> {
    Rejected(E),
    AtCapacity(E),
}

impl<E> JsonPoolFailure<E> {
    // formal: no decision — Return the original diagnostic carried by either outcome.
    pub fn into_error(self) -> E {
        match self {
            Self::Rejected(error) | Self::AtCapacity(error) => error,
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum InstructionDecoder<'a, P> {
    Pooled { pool: P, json: &'a str },
    Legacy { json: &'a str },
    Ignore,
}

// Rule — Require the qualified JSON suffix before choosing the original pooled or legacy decoder.
#[cfg_attr(verus_keep_ghost, verus_spec(decoder =>
    ensures acp_instruction_decoder_rule(json, pool, decoder),
))]
pub fn instruction_decoder<P>(json: Option<&str>, pool: Option<P>) -> InstructionDecoder<'_, P> {
    match (json, pool) {
        (Some(json), Some(pool)) => InstructionDecoder::Pooled { pool, json },
        (Some(json), None) => InstructionDecoder::Legacy { json },
        (None, _) => InstructionDecoder::Ignore,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum InstructionDecode<T, P, L> {
    Pooled(Result<T, JsonPoolFailure<P>>),
    Legacy(Result<T, L>),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum InstructionInspection<T> {
    Inspect(T),
    Ignore,
    Unavailable,
}

// Rule — Inspect the exact decoded frame. Only pooled capacity keeps legacy recovery uncertain.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures acp_instruction_decode_rule(observed, step),
))]
pub fn instruction_decode<T, P, L>(
    observed: InstructionDecode<T, P, L>,
) -> InstructionInspection<T> {
    match observed {
        InstructionDecode::Pooled(Ok(value)) | InstructionDecode::Legacy(Ok(value)) => {
            InstructionInspection::Inspect(value)
        }
        InstructionDecode::Pooled(Err(JsonPoolFailure::AtCapacity(_))) => {
            InstructionInspection::Unavailable
        }
        InstructionDecode::Pooled(Err(JsonPoolFailure::Rejected(_)))
        | InstructionDecode::Legacy(Err(_)) => InstructionInspection::Ignore,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsAcknowledgement {
    Confirmed,
    Refused,
}

// Rule — A mode setter acknowledges only with a JSON object.
#[cfg_attr(verus_keep_ghost, verus_spec(ack => ensures acp_mode_ack_rule(object, ack)))]
pub fn mode_acknowledgement(object: bool) -> SettingsAcknowledgement {
    if object {
        SettingsAcknowledgement::Confirmed
    } else {
        SettingsAcknowledgement::Refused
    }
}

// Rule — Missing and malformed option arrays refuse. A present array must contain one exact effort acknowledgement.
#[cfg_attr(verus_keep_ghost, verus_spec(ack =>
    requires (options matches Some(Some(rows)) ==> rows.obeys_prophetic_iter_laws()),
    ensures acp_effort_reply_rule(options, requested, ack),
))]
pub fn effort_reply<'a, I: Iterator<Item = EffortOption<'a>>>(
    options: Option<Option<I>>,
    requested: &str,
) -> SettingsAcknowledgement {
    if let Some(Some(rows)) = options {
        if effort_acknowledged(rows, requested) {
            return SettingsAcknowledgement::Confirmed;
        }
    }
    SettingsAcknowledgement::Refused
}
