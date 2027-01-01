use cma_sandbox_ops::agent_skills::response_rules::{
    ornn_envelope, ornn_material_authority, OrnnEnvelopeError, OrnnMaterialError,
};
use vstd::prelude::*;

verus! {

pub fn check_ornn_envelope_rule(body: u64) {
    let declared = ornn_envelope(true, Some(body));
    let empty_with_error = ornn_envelope::<u64>(true, None);
    let empty_without_error = ornn_envelope::<u64>(false, None);
    let present = ornn_envelope(false, Some(body));
    assert(declared == Err(OrnnEnvelopeError::ErrorPresent) && empty_with_error == Err(OrnnEnvelopeError::ErrorPresent) && empty_without_error == Err(OrnnEnvelopeError::DataMissing) && present == Ok(body)); // checks ornn_envelope_rule with ornn_response_client::check_ornn_envelope_rule in agent_skill_response::reports_the_envelope_error_before_missing_or_supplied_material
}

pub fn check_ornn_material_authority_rule(expected: &str, foreign: &str)
    requires expected@ != foreign@,
{
    let missing = ornn_material_authority(true, None, expected, foreign);
    let private = ornn_material_authority(true, Some(true), expected, expected);
    let foreign_public = ornn_material_authority(true, Some(false), expected, foreign);
    let matching_public = ornn_material_authority(true, Some(false), expected, expected);
    let matching_private = ornn_material_authority(false, Some(true), expected, expected);
    assert(missing == Err(OrnnMaterialError::PublicVisibilityRequired));
    assert(private == Err(OrnnMaterialError::PublicVisibilityRequired)); // checks ornn_material_authority_rule with ornn_response_client::check_ornn_material_authority_rule in agent_skill_response::shared_material_requires_the_exact_explicitly_public_skill
    assert(foreign_public == Err(OrnnMaterialError::IdentityChanged));
    assert(matching_public is Ok);
    assert(matching_private is Ok);
}

}
