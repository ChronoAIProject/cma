use cma_runtime_wire::provider_finality::provider_finality_identifier_rule;
use vstd::string::StringSliceAdditionalSpecFns;

use super::deployment_policy::positive_capacity_rule;

verus! {
pub open spec fn metadata_text_rule(text: &str, bound: usize, valid: bool) -> bool {
    valid <==> (text.spec_bytes().len() <= bound && provider_finality_identifier_rule(text@))
}

pub open spec fn ascii_decimal_byte(byte: u8) -> bool { 48 <= byte <= 57 }

pub open spec fn ascii_decimal_sequence(bytes: Seq<u8>) -> bool {
    forall |i: int| 0 <= i < bytes.len() ==> ascii_decimal_byte(#[trigger] bytes[i])
}

pub open spec fn decimal_bytes_value(bytes: Seq<u8>) -> int
    decreases bytes.len(),
{
    if bytes.len() == 0 { 0 } else { 10 * decimal_bytes_value(bytes.drop_last()) + bytes.last() as int - 48 }
}

pub open spec fn metadata_generation_rule(bytes: Seq<u8>, result: Option<u64>) -> bool {
    let value = decimal_bytes_value(bytes);
    result == if bytes.len() > 0 && bytes[0] != b'0' && ascii_decimal_sequence(bytes) && 0 < value <= u64::MAX {
        Some(value as u64)
    } else {
        None
    }
}


pub open spec fn absolute_deployment_path_rule(path: Seq<u8>, valid: bool) -> bool {
    valid <==> (path.len() > 0 && path[0] == 47u8
        && forall|i:int| 0 <= i < path.len() ==> (#[trigger] path[i]) != 0u8)
}

pub open spec fn deployment_spec_admission_rule(
    sandbox: &str, cpu: u32, memory: u32, home: Seq<u8>, supervisor: Seq<u8>, result: DeploymentSpecAdmission,
) -> bool {
    let sandbox_ok = metadata_text_rule(sandbox, 256, true);
    let capacity_ok = positive_capacity_rule(cpu, memory, true);
    let paths_ok = absolute_deployment_path_rule(home, true) && absolute_deployment_path_rule(supervisor, true);
    result == if !sandbox_ok { DeploymentSpecAdmission::InvalidSandbox }
        else if !capacity_ok { DeploymentSpecAdmission::InvalidCapacity }
        else if !paths_ok { DeploymentSpecAdmission::InvalidPaths }
        else { DeploymentSpecAdmission::Accepted }
}

pub open spec fn fingerprint_metadata_included_rule(name: &str, include: bool) -> bool {
    include <==> (name@ != "cma/control-plane"@ && name@ != "cma/runtime-allocation-key"@)
}

pub open spec fn image_identity_matches_rule(recorded: &str, rendered: &str, matches: bool) -> bool {
    matches <==> recorded@ == rendered@
}

pub open spec fn deployment_hash_length_rule(length: usize, encoded: u64) -> bool {
    encoded as int == if length as int > u64::MAX as int { u64::MAX as int } else { length as int }
}

pub open spec fn deployment_hash_timeout_rule(timeout: Option<u64>, frame: (u8, Option<u64>)) -> bool {
    frame == if timeout is Some { (1u8, timeout) } else { (0u8, None) }
}

#[verifier::prophetic]
pub open spec fn provider_metadata_field_defined<'a, F: Fn(MetadataField) -> Option<&'a str>>(lookup: F, field: MetadataField) -> bool {
    &&& lookup.requires((field,))
    &&& exists|answer: Option<&'a str>| #[trigger] lookup.ensures((field,), answer)
    &&& forall|left: Option<&'a str>, right: Option<&'a str>|
        #[trigger] lookup.ensures((field,), left) && #[trigger] lookup.ensures((field,), right) ==> left == right
}

#[verifier::prophetic]
pub open spec fn provider_metadata_lookup_defined<'a, F: Fn(MetadataField) -> Option<&'a str>>(lookup: F) -> bool {
    &&& provider_metadata_field_defined(lookup, MetadataField::Sandbox)
    &&& provider_metadata_field_defined(lookup, MetadataField::Specification)
    &&& provider_metadata_field_defined(lookup, MetadataField::Image)
    &&& provider_metadata_field_defined(lookup, MetadataField::Contract)
    &&& provider_metadata_field_defined(lookup, MetadataField::Generation)
}

#[verifier::prophetic]
pub open spec fn provider_metadata_value<'a, F: Fn(MetadataField) -> Option<&'a str>>(lookup: F, field: MetadataField) -> Option<&'a str> {
    choose|answer: Option<&'a str>| lookup.ensures((field,), answer)
}

pub open spec fn metadata_label_present(value: Option<&str>) -> bool {
    value is Some && cma_runtime_wire::nonblank_text_rule(value->0@, true)
}

#[verifier::prophetic]
pub open spec fn provider_metadata_admission_rule<'a, F: Fn(MetadataField) -> Option<&'a str>>(
    lookup: F, result: Result<ProviderMetadataView<'a>, ProviderMetadataRefusal>,
) -> bool {
    let sandbox = provider_metadata_value(lookup, MetadataField::Sandbox);
    let specification = provider_metadata_value(lookup, MetadataField::Specification);
    let image = provider_metadata_value(lookup, MetadataField::Image);
    let contract = provider_metadata_value(lookup, MetadataField::Contract);
    let generation = provider_metadata_value(lookup, MetadataField::Generation);
    if !metadata_label_present(sandbox) {
        result == Err(ProviderMetadataRefusal::Missing(MetadataField::Sandbox))
    } else if !metadata_text_rule(sandbox->0, 256, true) {
        result == Err(ProviderMetadataRefusal::Invalid(MetadataField::Sandbox))
    } else if !metadata_label_present(specification) {
        result == Err(ProviderMetadataRefusal::Missing(MetadataField::Specification))
    } else if !cma_runtime_wire::runtime_status::home_identity_rule(specification->0.spec_bytes()) {
        result == Err(ProviderMetadataRefusal::Invalid(MetadataField::Specification))
    } else if !metadata_label_present(image) {
        result == Err(ProviderMetadataRefusal::Missing(MetadataField::Image))
    } else if !cma_runtime_wire::runtime_status::home_identity_rule(image->0.spec_bytes()) {
        result == Err(ProviderMetadataRefusal::Invalid(MetadataField::Image))
    } else if !metadata_label_present(contract) {
        result == Err(ProviderMetadataRefusal::Missing(MetadataField::Contract))
    } else if !metadata_text_rule(contract->0, 64, true) {
        result == Err(ProviderMetadataRefusal::Invalid(MetadataField::Contract))
    } else if !metadata_label_present(generation) {
        result == Err(ProviderMetadataRefusal::Missing(MetadataField::Generation))
    } else if metadata_generation_rule(generation->0.spec_bytes(), None) {
        result == Err(ProviderMetadataRefusal::Invalid(MetadataField::Generation))
    } else {
        result is Ok
            && result->Ok_0.sandbox == sandbox->0
            && result->Ok_0.specification == specification->0
            && result->Ok_0.image == image->0
            && result->Ok_0.contract == contract->0
            && metadata_generation_rule(generation->0.spec_bytes(), Some(result->Ok_0.generation))
    }
}
}
