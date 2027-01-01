use cma_runtime_wire::byte_sink::{be_u64, framed_u64};
use super::deployment_metadata_policy::fingerprint_metadata_included_rule;
use vstd::string::StringSliceAdditionalSpecFns;
use vstd::utf8::encode_utf8;

verus! {

pub open spec fn provider_strings_prefix(values: Seq<String>, count: nat) -> Seq<u8>
    decreases count
{
    if count == 0 { Seq::empty() }
    else { provider_strings_prefix(values, (count - 1) as nat) + framed_u64(encode_utf8(values[count - 1]@)) }
}
pub open spec fn provider_pair_bytes(pair: (&str, &str)) -> Seq<u8> {
    framed_u64(pair.0.spec_bytes()) + framed_u64(pair.1.spec_bytes())
}
pub open spec fn provider_pairs_prefix(pairs: Seq<(&str, &str)>, count: nat) -> Seq<u8>
    decreases count
{
    if count == 0 { Seq::empty() }
    else { provider_pairs_prefix(pairs, (count - 1) as nat) + provider_pair_bytes(pairs[count - 1]) }
}
pub open spec fn stable_metadata_count(metadata: Seq<(&str, &str)>, count: nat) -> nat
    decreases count
{
    if count == 0 { 0 }
    else {
        stable_metadata_count(metadata, (count - 1) as nat)
            + if fingerprint_metadata_included_rule(metadata[count - 1].0, true) { 1nat } else { 0nat }
    }
}
pub open spec fn stable_metadata_prefix(metadata: Seq<(&str, &str)>, count: nat) -> Seq<u8>
    decreases count
{
    if count == 0 { Seq::empty() }
    else {
        let prior = stable_metadata_prefix(metadata, (count - 1) as nat);
        if fingerprint_metadata_included_rule(metadata[count - 1].0, true) {
            prior + provider_pair_bytes(metadata[count - 1])
        } else { prior }
    }
}
pub open spec fn recursive_fingerprint(metadata: Seq<(&str, &str)>) -> bool {
    exists|i: int| 0 <= i < metadata.len() && (#[trigger] metadata[i]).0@ == "cma/spec-sha256"@
}
pub open spec fn provider_fingerprint_strings_rule(before: Seq<u8>, after: Seq<u8>, values: Seq<String>) -> bool {
    after =~= before + be_u64(values.len() as u64) + provider_strings_prefix(values, values.len())
}
pub open spec fn provider_fingerprint_pairs_rule(before: Seq<u8>, after: Seq<u8>, pairs: Seq<(&str, &str)>) -> bool {
    after =~= before + be_u64(pairs.len() as u64) + provider_pairs_prefix(pairs, pairs.len())
}
pub open spec fn provider_metadata_frame_count_rule(metadata: Seq<(&str, &str)>, result: Option<usize>) -> bool {
    if recursive_fingerprint(metadata) {
        result is None
    } else {
        result is Some && result->0 as nat == stable_metadata_count(metadata, metadata.len())
    }
}
pub open spec fn provider_fingerprint_metadata_rule(before: Seq<u8>, after: Seq<u8>, metadata: Seq<(&str, &str)>) -> bool {
    after =~= before + be_u64(stable_metadata_count(metadata, metadata.len()) as u64)
        + stable_metadata_prefix(metadata, metadata.len())
}
pub open spec fn provider_timeout_bytes(timeout: Option<u64>) -> Seq<u8> {
    match timeout { None => seq![0u8], Some(value) => seq![1u8] + be_u64(value) }
}
pub open spec fn provider_fingerprint_base_rule(
    before: Seq<u8>, after: Seq<u8>, image: &str, entrypoint: Seq<String>, env: Seq<(&str, &str)>,
    resource_limits: Seq<(&str, &str)>, timeout: Option<u64>, metadata: Seq<(&str, &str)>, result: Result<(), ()>,
) -> bool {
    if recursive_fingerprint(metadata) { result == Err(()) && after =~= before }
    else {
        result == Ok(())
            && after =~= before + b"cma-provider-sandbox-request-v1\0"@ + framed_u64(image.spec_bytes())
                + be_u64(entrypoint.len() as u64) + provider_strings_prefix(entrypoint, entrypoint.len())
                + be_u64(env.len() as u64) + provider_pairs_prefix(env, env.len())
                + be_u64(resource_limits.len() as u64) + provider_pairs_prefix(resource_limits, resource_limits.len())
                + provider_timeout_bytes(timeout)
                + be_u64(stable_metadata_count(metadata, metadata.len()) as u64)
                + stable_metadata_prefix(metadata, metadata.len())
    }
}
pub open spec fn provider_fingerprint_volumes_rule(before: Seq<u8>, after: Seq<u8>, volumes: Option<&str>) -> bool {
    after =~= before + match volumes {
        None => Seq::empty(),
        Some(volumes) => b"\0cma-provider-volumes-v1\0"@ + framed_u64(volumes.spec_bytes()),
    }
}
}
