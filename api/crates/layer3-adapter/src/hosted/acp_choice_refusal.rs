//! Decide whether the provider has definitely refused a retained setting.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("acp_choice_refusal_spec.rs");

// JSON-RPC 2.0 §5.1: Invalid params and Internal error.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(super) const INVALID_PARAMS: i64 = -32602;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(super) const INTERNAL_ERROR: i64 = -32603;

#[derive(Clone, Copy)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(super) enum ChoiceCall {
    Model,
    Effort,
}

#[derive(Clone, Copy)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(super) enum RefusalDetail {
    UnknownModel,
    UnsupportedModelEffort,
    UnsupportedConfigEffort,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(super) enum RefusalAction {
    AwaitConfirmation,
    RetryOnce,
    KeepCurrent,
}

/// Only a refusal documented for this RPC permits retaining the current value.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures retained_choice_refusal(method, code, detail, retry_available, result)
))]
pub(super) fn classify_choice_refusal(
    method: ChoiceCall,
    code: Option<i64>,
    detail: RefusalDetail,
    retry_available: bool,
) -> RefusalAction {
    match (method, code, detail) {
        (ChoiceCall::Model, Some(INTERNAL_ERROR), RefusalDetail::UnknownModel) => {
            if retry_available {
                RefusalAction::RetryOnce
            } else {
                RefusalAction::KeepCurrent
            }
        }
        (ChoiceCall::Model, Some(INVALID_PARAMS), RefusalDetail::UnsupportedModelEffort)
        | (ChoiceCall::Effort, Some(INVALID_PARAMS), RefusalDetail::UnsupportedConfigEffort) => {
            RefusalAction::KeepCurrent
        }
        _ => RefusalAction::AwaitConfirmation,
    }
}
