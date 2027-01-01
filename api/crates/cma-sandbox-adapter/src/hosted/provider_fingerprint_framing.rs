//! Exact ordered bytes of the retained provider specification fingerprint.

use super::deployment_metadata_policy::{deployment_hash_length, fingerprint_metadata_included};
use cma_runtime_wire::byte_sink::{append_u64, field_u64, ByteSink};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("provider_fingerprint_framing_spec.rs");

// Rule — Include the original string count, then every exact UTF-8 string.
#[cfg_attr(verus_keep_ghost, verus_spec(ensures provider_fingerprint_strings_rule(old(sink).written(), final(sink).written(), values@)))]
pub fn encode_provider_strings(sink: &mut impl ByteSink, values: &[String]) {
    append_u64(sink, deployment_hash_length(values.len()));
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= values.len(),
            sink.written() =~= old(sink).written() + be_u64(values.len() as u64) + provider_strings_prefix(values@, index as nat),
        decreases values.len() - index,
    ))]
    while index < values.len() {
        field_u64(sink, values[index].as_str());
        index += 1;
    }
}

// Rule — Include the original ordered map snapshot, with every key and value.
#[cfg_attr(verus_keep_ghost, verus_spec(ensures provider_fingerprint_pairs_rule(old(sink).written(), final(sink).written(), pairs@)))]
pub fn encode_provider_pairs(sink: &mut impl ByteSink, pairs: &[(&str, &str)]) {
    append_u64(sink, deployment_hash_length(pairs.len()));
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= pairs.len(),
            sink.written() =~= old(sink).written() + be_u64(pairs.len() as u64) + provider_pairs_prefix(pairs@, index as nat),
        decreases pairs.len() - index,
    ))]
    while index < pairs.len() {
        field_u64(sink, pairs[index].0);
        field_u64(sink, pairs[index].1);
        index += 1;
    }
}

// Rule — A retained fingerprint key in the original metadata refuses the
// request; otherwise return the exact count of stable metadata entries.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provider_metadata_frame_count_rule(metadata@, result)))]
pub fn provider_metadata_frame_count(metadata: &[(&str, &str)]) -> Option<usize> {
    let mut count = 0usize;
    let mut index = 0usize;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= metadata.len(), count <= index,
            count as nat == stable_metadata_count(metadata@, index as nat),
            forall|i: int| 0 <= i < index ==> (#[trigger] metadata@[i]).0@ != "cma/spec-sha256"@,
        decreases metadata.len() - index,
    ))]
    while index < metadata.len() {
        let key = metadata[index].0;
        if key == "cma/spec-sha256" {
            return None;
        }
        if fingerprint_metadata_included(key) {
            count += 1;
        }
        index += 1;
    }
    Some(count)
}

// Rule — Frame the exact stable metadata pairs and omit only the two original
// volatile provider keys.
#[cfg_attr(verus_keep_ghost, verus_spec(
    requires count as nat == stable_metadata_count(metadata@, metadata@.len()),
    ensures provider_fingerprint_metadata_rule(old(sink).written(), final(sink).written(), metadata@),
))]
pub fn encode_provider_metadata(sink: &mut impl ByteSink, metadata: &[(&str, &str)], count: usize) {
    append_u64(sink, deployment_hash_length(count));
    let mut index = 0usize;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= metadata.len(), count as nat == stable_metadata_count(metadata@, metadata@.len()),
            sink.written() =~= old(sink).written() + be_u64(count as u64) + stable_metadata_prefix(metadata@, index as nat),
        decreases metadata.len() - index,
    ))]
    while index < metadata.len() {
        let (key, value) = metadata[index];
        if fingerprint_metadata_included(key) {
            field_u64(sink, key);
            field_u64(sink, value);
        }
        index += 1;
    }
}

// Rule — Refuse a recursive fingerprint before hashing any bytes. The base
// frame includes each actual ordered field and the exact optional timeout.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures provider_fingerprint_base_rule(old(sink).written(), final(sink).written(), image, entrypoint@, env@, resource_limits@, timeout, metadata@, result),
))]
pub fn encode_provider_fingerprint_base(
    sink: &mut impl ByteSink, image: &str, entrypoint: &[String], env: &[(&str, &str)],
    resource_limits: &[(&str, &str)], timeout: Option<u64>, metadata: &[(&str, &str)],
) -> Result<(), ()> {
    let Some(count) = provider_metadata_frame_count(metadata) else {
        return Err(());
    };
    sink.append(b"cma-provider-sandbox-request-v1\0");
    field_u64(sink, image);
    encode_provider_strings(sink, entrypoint);
    encode_provider_pairs(sink, env);
    encode_provider_pairs(sink, resource_limits);
    match timeout {
        None => sink.append(&[0]),
        Some(timeout) => {
            sink.append(&[1]);
            append_u64(sink, timeout);
        }
    }
    encode_provider_metadata(sink, metadata, count);
    Ok(())
}

// Rule — A volume-free request keeps its original identity. An encoded volume
// list extends the fingerprint with its original domain and complete UTF-8 text.
#[cfg_attr(verus_keep_ghost, verus_spec(ensures provider_fingerprint_volumes_rule(old(sink).written(), final(sink).written(), volumes)))]
pub fn encode_provider_fingerprint_volumes(sink: &mut impl ByteSink, volumes: Option<&str>) {
    if let Some(volumes) = volumes {
        sink.append(b"\0cma-provider-volumes-v1\0");
        field_u64(sink, volumes);
    }
}
