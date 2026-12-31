//! Fact identity and hold selection for measured publication.
use crate::completeness_publication_rules::CompletenessBindings;
use crate::measured_completeness_rules::measured_resource_matches;
use crate::measured_record_rules::hex_nibble;
use crate::sandbox_usage_evidence::MeasuredError;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("measured_freeze_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MeasuredFreezeIdentity<'a> {
    pub retained_fact: Option<&'a str>,
    pub revision: u64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures measured_freeze_identity_rule(previous, result)
))]
pub fn measured_freeze_identity(previous: Option<(&str, u64)>) -> Option<MeasuredFreezeIdentity<'_>> {
    let Some((fact, revision)) = previous else {
        return Some(MeasuredFreezeIdentity {
            retained_fact: None,
            revision: 1,
        });
    };
    if revision >= i64::MAX as u64 {
        return None;
    }
    Some(MeasuredFreezeIdentity {
        retained_fact: Some(fact),
        revision: revision + 1,
    })
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures measured_freeze_hold_rule(prepared, attribution, previous, current, result)
))]
pub fn measured_freeze_hold<'a>(
    prepared: Option<&'a str>,
    attribution: Option<&'a str>,
    previous: Option<&CompletenessBindings<'_>>,
    current: &CompletenessBindings<'_>,
) -> Option<&'a str> {
    if let Some(previous) = previous {
        if !measured_resource_matches(previous, current) {
            return Some("immutable_resource_conflict");
        }
    }
    match prepared {
        Some(reason) => Some(reason),
        None => attribution,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum MeasuredFreezeEvidence<T> {
    Frozen(T),
    RejectedAttribution,
    Invalid,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures measured_freeze_evidence_rule(observed, result)
))]
pub fn measured_freeze_evidence<T>(observed: Result<T, MeasuredError>) -> MeasuredFreezeEvidence<T> {
    match observed {
        Ok(frozen) => MeasuredFreezeEvidence::Frozen(frozen),
        Err(MeasuredError::Attribution) => MeasuredFreezeEvidence::RejectedAttribution,
        Err(_) => MeasuredFreezeEvidence::Invalid,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(admitted =>
    ensures measured_manifest_size_admitted_rule(encoded_bytes, admitted)
))]
pub fn measured_manifest_size_admitted(encoded_bytes: usize) -> bool {
    let max_manifest_bytes = 4 * 1024 * 1024;
    encoded_bytes <= max_manifest_bytes
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RejectedSampleBits {
    pub timestamp: u64,
    pub value: Option<u64>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(encoded =>
    ensures measured_sample_hex_rule(bits, encoded@)
))]
pub fn measured_sample_hex(bits: u64) -> String {
    let mut encoded = String::new();
    let mut index = 0u32;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= 16, encoded@.len() == index,
            forall |i: int| 0 <= i < index ==> #[trigger]
                encoded@[i] == measured_sample_digit(bits, i as u32),
        decreases 16 - index,
    ))]
    while index < 16 {
        let shift = (15 - index) * 4;
        let digit = (bits >> shift) & 15;
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(((bits >> shift) & 15u64) < 16u64) by(bit_vector);
        }
        encoded.push(hex_nibble(digit as u8) as char);
        index += 1;
    }
    encoded
}

#[cfg_attr(verus_keep_ghost, verus_spec(encoded =>
    ensures measured_rejected_series_rule(samples@, encoded)
))]
pub fn measured_rejected_series(samples: &[RejectedSampleBits]) -> Option<Vec<[String; 2]>> {
    let mut encoded = Vec::with_capacity(samples.len());
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= samples.len(),
            measured_rejected_series_prefix(samples@, encoded@, index as int),
        decreases samples.len() - index,
    ))]
    while index < samples.len() {
        let sample = &samples[index];
        let Some(value) = sample.value else {
            return None;
        };
        encoded.push([measured_sample_hex(sample.timestamp), measured_sample_hex(value)]);
        index += 1;
    }
    Some(encoded)
}

#[cfg_attr(verus_keep_ghost, verus_spec(encoded =>
    ensures measured_rejected_sample_bits_rule(series@, encoded)
))]
pub fn measured_rejected_sample_bits(
    series: &[Vec<RejectedSampleBits>],
) -> Option<Vec<Vec<[String; 2]>>> {
    let mut encoded = Vec::with_capacity(series.len());
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= series.len(),
            measured_rejected_sample_prefix(series@, encoded@, index as int),
        decreases series.len() - index,
    ))]
    while index < series.len() {
        match measured_rejected_series(&series[index]) {
            Some(row) => encoded.push(row),
            None => return None,
        }
        index += 1;
    }
    Some(encoded)
}
