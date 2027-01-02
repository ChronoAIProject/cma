//! Qualify retained provider observations before using their records.

use super::rules::{
    next_credential_generation, pause_source_authority_matches, revive_credential_generation_matches,
    revive_source_authority_matches, LossRollbackEvidence, PauseReplayTarget, ProviderClaimVersion,
    RetainedPauseSource, RetainedReviveSource, ReviveAllocation,
};
use crate::rules::retained_text;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("source_rules_spec.rs");

/// Driver observations of the optional stored renewal.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RenewalColumn<Value> {
    Missing,
    Null,
    Present(Value),
}

// Rule — Supply the original credential source, ordered reaches, selected connection and generation floor to the digest.
#[cfg_attr(verus_keep_ghost, verus_spec(fields =>
    ensures credential_scope_digest_input_result(source, reaches, connection, floor, &fields),
))]
pub fn credential_scope_digest_input<'a, Source, Service, Connection>(
    source: &'a Source,
    reaches: Vec<Service>,
    connection: Option<&'a Connection>,
    floor: u64,
) -> (&'a Source, Vec<Service>, Option<&'a Connection>, u64) {
    (source, reaches, connection, floor)
}

// Rule — A new renewal names the exact next generation and reads the scope only after reserving that generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires current < u64::MAX ==> one_renewal_scope_answer(scope),
    ensures next_renewal_and_scope_result(current, &conflict, scope, &result),
))]
pub fn qualify_next_renewal_and_scope<Error>(
    current: u64,
    conflict: Error,
    scope: impl FnOnce(()) -> Result<String, Error>,
) -> Result<(u64, String), Error> {
    let Some(generation) = next_credential_generation(current) else {
        return Err(conflict);
    };
    Ok((generation, scope(())?))
}

// Rule — A stored renewal must name the exact successor and current credential scope.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires renewal_questions(column, current, decode, scope),
    ensures admitted_renewal_result(column, current, &conflict, decode, scope, &result),
))]
pub fn qualify_admitted_renewal<Value, Error>(
    column: RenewalColumn<Value>,
    current: u64,
    conflict: Error,
    decode: impl FnOnce(Value) -> Result<(u64, String), Error>,
    scope: impl FnOnce(()) -> Result<String, Error>,
) -> Result<Option<u64>, Error> {
    let RenewalColumn::Present(value) = column else {
        return Ok(None);
    };
    let (generation, stored_scope) = decode(value)?;
    if !revive_credential_generation_matches(current, generation) {
        return Err(conflict);
    }
    let scope = scope(())?;
    if retained_text(Some(stored_scope.as_str()), scope.as_str()).is_ok() {
        Ok(Some(generation))
    } else {
        Err(conflict)
    }
}

// Rule — A retained source needs the original stored image and an absent source does not read it.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires source.is_some() ==> one_provider_answer(read_image, ()),
    ensures verified_revive_source_result(source, read_image, &unverified, &result),
))]
pub fn qualify_verified_revive_source<'a, Source, ImageError, Error>(
    source: Option<(Source, &'a str)>,
    read_image: impl FnOnce(()) -> Result<&'a str, ImageError>,
    unverified: Error,
) -> Result<Source, Error> {
    let Some((source, expected_image)) = source else {
        return Err(unverified);
    };
    let Ok(image) = read_image(()) else {
        return Err(unverified);
    };
    if retained_text(Some(image), expected_image).is_ok() {
        Ok(source)
    } else {
        Err(unverified)
    }
}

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

// Rule — Preserve the original decode error or return the same permit after checking its authority.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires decoded matches Ok(permit) ==> one_provider_answer(verify, &permit),
    ensures forward_provider_permit_result(&decoded, verify, &result),
))]
pub fn qualify_forward_provider_permit<Permit, Error>(
    decoded: Result<Permit, Error>,
    verify: impl FnOnce(&Permit) -> Result<(), Error>,
) -> Result<Permit, Error> {
    let permit = decoded?;
    verify(&permit)?;
    Ok(permit)
}

// Rule — A Pause reads and validates the retained Home before comparing its provider custody.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires pause_source_questions(runtime, read_home, validate, observe),
    ensures pause_provider_source_result(runtime, requested, &conflict, read_home, validate, observe, &result),
))]
pub fn qualify_pause_provider_source<'a, Runtime, Home, ValidationError, Error>(
    runtime: Option<Runtime>,
    requested: &PauseReplayTarget<'a>,
    conflict: Error,
    read_home: impl FnOnce(()) -> Option<Home>,
    validate: impl FnOnce(Home) -> Result<(), ValidationError>,
    observe: impl FnOnce((Runtime, Home)) -> RetainedPauseSource<'a>,
) -> Result<Runtime, Error>
where
    Runtime: Copy,
    Home: Copy,
{
    let Some(runtime) = runtime else {
        return Err(conflict);
    };
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! {
        let ghost read_home_answer = read_home;
        let ghost validate_answer = validate;
    }
    let Some(home) = read_home(()) else {
        return Err(conflict);
    };
    let validation = validate(home);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(validate_answer.ensures((home,), validation));
    }
    let Ok(()) = validation else {
        return Err(conflict);
    };
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(read_home_answer.ensures(((),), Some(home)));
        assert(validation.is_ok());
        assert(one_provider_answer(observe, (runtime, home)));
    }
    let actual = observe((runtime, home));
    if pause_source_authority_matches(&actual, requested) {
        Ok(runtime)
    } else {
        Err(conflict)
    }
}

// Rule — A Revive qualifies the verified original provider source before testing Home and runtime finality.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires revive_source_questions(&source, requested, read_recovery, read_home, read_controller,
        read_claim, observe, validate, quiescence),
    ensures revive_provider_source_result(&source, requested, &conflict, read_recovery, read_home,
        read_controller, read_claim, observe, validate, quiescence, &result),
))]
pub fn qualify_revive_provider_source<
    'a,
    Runtime,
    Recovery: Copy,
    Home: Copy,
    ValidationError,
    QuiescenceError,
    Error,
>(
    source: Result<Runtime, Error>,
    requested: &ReviveAllocation<'a>,
    conflict: Error,
    read_recovery: impl FnOnce(()) -> Option<Recovery>,
    read_home: impl FnOnce(()) -> Option<Home>,
    read_controller: impl FnOnce(Home) -> Option<&'a str>,
    read_claim: impl FnOnce(Home) -> Result<Option<ProviderClaimVersion<'a>>, Error>,
    observe: impl FnOnce(
        (Runtime, Recovery, &'a str, ProviderClaimVersion<'a>),
    ) -> RetainedReviveSource<'a>,
    validate: impl FnOnce(Recovery) -> Result<(), ValidationError>,
    quiescence: impl FnOnce(()) -> Result<(), QuiescenceError>,
) -> Result<(), Error> {
    let source = source?;
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! {
        let ghost recovery_answer = read_recovery;
        let ghost home_answer = read_home;
        let ghost controller_answer = read_controller;
        let ghost claim_answer = read_claim;
        let ghost observe_answer = observe;
        let ghost validate_answer = validate;
    }
    let Some(recovery) = read_recovery(()) else {
        return Err(conflict);
    };
    let Some(home) = read_home(()) else {
        return Err(conflict);
    };
    let Some(controller) = read_controller(home) else {
        return Err(conflict);
    };
    let Some(claim) = read_claim(home)? else {
        return Err(conflict);
    };
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! {
        let ghost observed_question = (source, recovery, controller, claim);
    }
    let actual = observe((source, recovery, controller, claim));
    if !revive_source_authority_matches(&actual, requested) {
        return Err(conflict);
    }
    let validation = validate(recovery);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(validate_answer.ensures((recovery,), validation));
    }
    let Ok(()) = validation else {
        return Err(conflict);
    };
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(recovery_answer.ensures(((),), Some(recovery)));
        assert(home_answer.ensures(((),), Some(home)));
        assert(controller_answer.ensures((home,), Some(controller)));
        assert(claim_answer.ensures((home,), Ok(Some(claim))));
        assert(observe_answer.ensures((observed_question,), actual));
        assert(eligible_revive_source(&actual, requested));
        assert(validation.is_ok());
        assert(one_provider_answer(quiescence, ()));
    }
    let Ok(()) = quiescence(()) else {
        return Err(conflict);
    };
    Ok(())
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
