//! Qualify retained provider evidence.

use super::rules::LossRollbackEvidence;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("source_rules_spec.rs");

// Rule — A missing or wrong-shape permit has the original conflict; a readable document returns the exact decode result.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires document matches Ok(document) ==> one_provider_answer(decode, document),
    ensures decoded_forward_provider_permit_result(document, &missing, decode, &result),
))]
pub fn decode_forward_permit_observation<Document, Permit, DocumentError, Error>(
    document: Result<Document, DocumentError>,
    missing: Error,
    decode: impl FnOnce(Document) -> Result<Permit, Error>,
) -> Result<Permit, Error> {
    match document {
        Ok(document) => decode(document),
        Err(_) => Err(missing),
    }
}

// Rule — Unlaunched rollback returns its text read outcome. Dispatched rollback decodes the original dispatch and then its permit.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires settled_rollback_questions(evidence, unlaunched, decode_dispatch, decode_permit, compare),
    ensures settled_rollback_result(evidence, unlaunched, decode_dispatch, decode_permit, compare, &result),
))]
pub fn qualify_settled_loss_rollback<
    Source,
    Home,
    Dispatch,
    Permit,
    DecodedDispatch,
    DecodedPermit,
    Error,
>(
    evidence: LossRollbackEvidence<Source, Home, Dispatch, Permit>,
    unlaunched: impl FnOnce((Source, Home)) -> Result<bool, Error>,
    decode_dispatch: impl FnOnce(Dispatch) -> Result<DecodedDispatch, Error>,
    decode_permit: impl FnOnce(Permit) -> Result<DecodedPermit, Error>,
    compare: impl FnOnce((Source, Home, DecodedDispatch, DecodedPermit)) -> bool,
) -> Result<bool, Error> {
    match evidence {
        LossRollbackEvidence::Incomplete => Ok(false),
        LossRollbackEvidence::Unlaunched { source, home } => unlaunched((source, home)),
        LossRollbackEvidence::Dispatched {
            source,
            home,
            dispatch,
            permit,
        } => {
            let dispatch = decode_dispatch(dispatch)?;
            let permit = decode_permit(permit)?;
            Ok(compare((source, home, dispatch, permit)))
        }
    }
}
