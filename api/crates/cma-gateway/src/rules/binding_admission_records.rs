//! Plans for admission readback and retained binding BSON envelopes.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("binding_admission_records_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum BindingAdmission<F> {
    Unbound,
    Fence(F),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_admission_action_rule(fence, &result)))]
pub fn binding_admission_action<F>(fence: Option<F>) -> BindingAdmission<F> {
    match fence {
        Some(fence) => BindingAdmission::Fence(fence),
        None => BindingAdmission::Unbound,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_read_address_rule(id, result)))]
pub fn binding_read_address(id: &str) -> (&'static str, &str) {
    ("_id", id)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_document_address_rule(id, schema, result)))]
pub fn binding_document_address(
    id: &str,
    schema: i64,
) -> ((&'static str, &str), (&'static str, i64)) {
    (
        binding_read_address(id),
        ("document_schema_version", schema),
    )
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_admission_child_rule(binding, generation, conversation, result)))]
pub fn binding_admission_child<'a>(
    binding: &'a str,
    generation: u64,
    conversation: Option<&'a str>,
) -> Option<(&'static str, &'a str, u64, &'a str)> {
    Some(("_id", binding, generation, conversation?))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum BindingReadError<E> {
    Missing,
    Decode(E),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_admission_read_rule(&observation, &result)))]
pub fn binding_admission_read<T, E>(
    observation: Option<Result<T, E>>,
) -> Result<T, BindingReadError<E>> {
    match observation {
        Some(Ok(row)) => Ok(row),
        Some(Err(error)) => Err(BindingReadError::Decode(error)),
        None => Err(BindingReadError::Missing),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires forall |error: Result<T, D>| #[trigger] convert.requires((error,)),
    ensures binding_abort_rule(&aborted, convert, &result)
))]
pub fn binding_abort_result<T, D>(
    aborted: Result<T, D>,
    convert: impl FnOnce(Result<T, D>) -> T,
) -> T {
    match aborted {
        Ok(domain) => domain,
        failure => convert(failure),
    }
}

// formal: core — Keep the original domain refusal and adapt the original driver error. | Driver error and caller conversion | binding_abort_result
pub fn map_binding_abort<T, D>(aborted: Result<T, D>, unavailable: impl FnOnce(D) -> T) -> T {
    binding_abort_result(aborted, |failure| match failure {
        Ok(domain) => domain,
        Err(driver) => unavailable(driver),
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct BindingEnvelope {
    pub revision: (&'static str, i64),
    pub generation: (&'static str, i64),
    pub pending: (&'static str, bool),
    pub record: &'static str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_envelope_rule(revision, generation, pending, &result)))]
pub fn binding_envelope(revision: i64, generation: i64, pending: bool) -> BindingEnvelope {
    BindingEnvelope {
        revision: ("revision", revision),
        generation: ("generation", generation),
        pending: ("pending", pending),
        record: "record",
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_reset_decode_rule(&observation, &result)))]
pub fn binding_reset_decode<T, E>(
    observation: Option<Result<T, E>>,
) -> Result<Option<T>, &'static str> {
    match observation {
        None => Ok(None),
        Some(Ok(state)) => Ok(Some(state)),
        Some(Err(_)) => Err("invalid conversation reset state"),
    }
}
