//! Decisions about restoring settings on an attached ACP session.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
use vstd::string::StringSliceAdditionalSpecFns;
#[cfg(verus_keep_ghost)]
include!("acp_handshake_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum Greeting<Hello> {
    Fresh(Hello),
    Existing,
}

/// What an initialized bridge proves about its own completed opens when the
/// caller holds no conversation identifier.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CurrentOpen {
    /// Exactly one completed, live open on this bridge process, with this
    /// Agent's exact binding. It is the open an interrupted attempt created.
    Adopt(String),
    /// An open is still running on this bridge; retry instead of duplicating it.
    InFlight,
    /// A correlated current response reports no completed or pending opens.
    Empty,
    /// A legacy peer explicitly lacks the current-open action.
    Legacy,
    /// Nothing provable: an older runtime, no open, several, or another binding.
    Unproven,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SessionAttachment {
    FreshLoad,
    FreshNew,
    PreparedRebind,
    LiveRejoin,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AttachSettings {
    DeferPermission,
    ReplayContext,
    Restore,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attachment_settings_rule(pinned, greeting, context_sequence, result)))]
pub fn attach_settings<Hello>(
    pinned: bool,
    greeting: &Greeting<Hello>,
    context_sequence: Option<u64>,
) -> AttachSettings {
    if pinned {
        AttachSettings::DeferPermission
    } else if matches!(greeting, Greeting::Existing) && context_sequence.is_some() {
        AttachSettings::ReplayContext
    } else {
        AttachSettings::Restore
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attachment_loaded_rule(attachment, mode_reloaded, result)))]
pub fn loaded_for_settings(attachment: SessionAttachment, mode_reloaded: bool) -> bool {
    matches!(
        attachment,
        SessionAttachment::FreshLoad | SessionAttachment::PreparedRebind
    ) || mode_reloaded
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures mode_repair_inputs_rule(repair, error, result)))]
pub fn mode_repair_inputs<R, E>(repair: Option<R>, error: Option<&E>) -> Option<(R, &E)> {
    match (repair, error) {
        (Some(repair), Some(error)) => Some((repair, error)),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ModeError<'a> {
    pub error_fields: Option<usize>,
    pub code: Option<i64>,
    pub message: Option<&'a str>,
    pub data_fields: Option<usize>,
    pub details: Option<&'a str>,
}

// cma-codex-acp/src/jsonrpc.rs: RpcError::session_not_found emits this code.
#[cfg_attr(verus_keep_ghost, verus_verify)]
const INTERNAL_ERROR: i64 = -32603;

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures missing_mode_session_rule(&error, expected_details, result)))]
pub fn missing_mode_session(error: ModeError<'_>, expected_details: &str) -> bool {
    error.error_fields == Some(3)
        && error.code == Some(INTERNAL_ERROR)
        && error.data_fields == Some(1)
        && match (error.message, error.details) {
            (Some(message), Some(details)) => {
                message == "Internal error" && details == expected_details
            }
            _ => false,
        }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ModeConfirmation {
    InitialReply,
    AfterReload,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures mode_recovery_rule(current, result)))]
pub fn mode_recovery(current: &CurrentOpen) -> ModeConfirmation {
    match current {
        CurrentOpen::Empty => ModeConfirmation::AfterReload,
        _ => ModeConfirmation::InitialReply,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures mode_confirmation_rule(confirmation, acknowledgement, result)))]
pub fn confirmed_mode<E>(
    confirmation: ModeConfirmation,
    acknowledgement: Result<(), E>,
) -> Result<bool, E> {
    match acknowledgement {
        Ok(()) => Ok(matches!(confirmation, ModeConfirmation::AfterReload)),
        Err(error) => Err(error),
    }
}


#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures device_authentication_id_rule(id.spec_bytes(), allowed)))]
pub fn device_authentication_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    if bytes.len() < 6 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant bytes@ == id.spec_bytes(), bytes.len() >= 6,
            index <= bytes.len() - 5,
            forall |prior: int| 0 <= prior < index ==> !#[trigger] device_authentication_at(bytes@, prior),
        decreases bytes.len() - index,
    ))]
    while index <= bytes.len() - 6 {
        if bytes[index] == b'd' && bytes[index + 1] == b'e'
            && bytes[index + 2] == b'v' && bytes[index + 3] == b'i'
            && bytes[index + 4] == b'c' && bytes[index + 5] == b'e'
        {
            #[cfg(verus_keep_ghost)]
            proof! { assert(device_authentication_at(bytes@, index as int)); }
            return true;
        }
        #[cfg(verus_keep_ghost)]
        proof! { assert(!device_authentication_at(bytes@, index as int)); }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    proof! {
        assert forall |candidate: int| !#[trigger] device_authentication_at(bytes@, candidate) by {
            if 0 <= candidate && candidate + 6 <= bytes@.len() {
                assert(candidate < index);
            }
        }
    }
    false
}
