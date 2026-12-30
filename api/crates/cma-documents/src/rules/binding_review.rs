use super::{option_text_equal, DocumentError};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("binding_review_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct NamespaceBinding<'a> {
    pub activation: &'a str,
    pub inventory: &'a str,
    pub namespace: &'a str,
}

/// Rule — A namespace write requires the ready activation and exact inventory, and carries the requested binding unchanged.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures bind_activation_result(ready, activation, inventory, requested, result)))]
pub fn bind_activation<'a>(
    ready: bool,
    activation: Option<&str>,
    inventory: Option<&str>,
    requested: NamespaceBinding<'a>,
) -> Result<NamespaceBinding<'a>, DocumentError> {
    if ready
        && option_text_equal(activation, Some(requested.activation))
        && option_text_equal(inventory, Some(requested.inventory))
    {
        Ok(requested)
    } else {
        Err(DocumentError::Conflict)
    }
}

/// Rule — Confirm that the same activation and inventory were read back with generations enabled.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_readback_result(activation, inventory, requested_activation, requested_inventory, enabled, result)))]
pub fn binding_readback(
    activation: &str,
    inventory: &str,
    requested_activation: &str,
    requested_inventory: &str,
    enabled: Result<bool, DocumentError>,
) -> Result<(), DocumentError> {
    if activation != requested_activation || inventory != requested_inventory {
        return Err(DocumentError::Conflict);
    }
    if enabled? {
        Ok(())
    } else {
        Err(DocumentError::Conflict)
    }
}

/// Rule — Requested custody requires an activation, and a required or bound activation needs verification.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures verify_binding_result(required, activation, bound, result)))]
pub fn verify_binding(
    required: bool,
    activation: bool,
    bound: bool,
) -> Result<bool, DocumentError> {
    if activation {
        Ok(required || bound)
    } else if required {
        Err(DocumentError::Unavailable)
    } else {
        Ok(false)
    }
}

/// Rule — Readiness requires both an accepted namespace binding and an enabled generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reclamation_readiness_result(binding_valid, generation, result)))]
pub fn reclamation_readiness(
    binding_valid: bool,
    generation: Result<bool, DocumentError>,
) -> Result<bool, DocumentError> {
    if binding_valid {
        generation
    } else {
        Ok(false)
    }
}

/// Rule — Reclamation operations require active source generations.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures require_generations_result(enabled, result)))]
pub fn require_generations(enabled: bool) -> Result<(), DocumentError> {
    if enabled {
        Ok(())
    } else {
        Err(DocumentError::Unavailable)
    }
}
