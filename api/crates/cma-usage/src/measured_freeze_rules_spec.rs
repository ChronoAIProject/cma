use crate::measured_completeness_rules::measured_resource_matches_rule;

verus! {

pub open spec fn measured_freeze_identity_rule(
    previous: Option<(&str, u64)>, result: Option<MeasuredFreezeIdentity<'_>>,
) -> bool {
    match previous {
        None => result matches Some(identity)
            && identity.retained_fact.is_none() && identity.revision == 1,
        Some((fact, revision)) => {
            &&& result.is_some() == (revision < i64::MAX as u64)
            &&& result matches Some(identity) ==> (
                identity.retained_fact == Some(fact) && identity.revision as int == revision as int + 1
            )
        },
    }
}

pub open spec fn measured_freeze_hold_rule<'a>(
    prepared: Option<&'a str>, attribution: Option<&'a str>,
    previous: Option<&CompletenessBindings<'_>>, current: &CompletenessBindings<'_>,
    result: Option<&'a str>,
) -> bool {
    let changed = previous matches Some(resource)
        && !measured_resource_matches_rule(resource, current, true);
    &&& changed ==> result == Some("immutable_resource_conflict")
    &&& !changed && prepared.is_some() ==> result == prepared
    &&& !changed && prepared.is_none() ==> result == attribution
}

pub open spec fn measured_freeze_evidence_rule<T>(
    observed: Result<T, MeasuredError>, result: MeasuredFreezeEvidence<T>,
) -> bool {
    match result {
        MeasuredFreezeEvidence::Frozen(frozen) => observed == Ok(frozen),
        MeasuredFreezeEvidence::RejectedAttribution => observed == Err(MeasuredError::Attribution),
        MeasuredFreezeEvidence::Invalid => observed.is_err() && observed != Err(MeasuredError::Attribution),
    }
}

pub open spec fn measured_manifest_size_admitted_rule(encoded_bytes: usize, admitted: bool) -> bool {
    admitted == (encoded_bytes <= 4_194_304)
}

pub open spec fn measured_sample_digit(bits: u64, index: u32) -> char {
    let shift = ((15 - index) * 4) as u32;
    crate::measured_record_rules::measured_hex_nibble(((bits >> shift) & 15) as u8) as char
}

pub open spec fn measured_sample_hex_rule(bits: u64, encoded: Seq<char>) -> bool {
    &&& encoded.len() == 16
    &&& forall |i: int| 0 <= i < 16 ==> #[trigger] encoded[i] == measured_sample_digit(bits, i as u32)
}

pub open spec fn measured_rejected_pair(sample: RejectedSampleBits, encoded: [String; 2]) -> bool {
    sample.value matches Some(value)
        && measured_sample_hex_rule(sample.timestamp, encoded@[0]@)
        && measured_sample_hex_rule(value, encoded@[1]@)
}

pub open spec fn measured_samples_present(samples: Seq<RejectedSampleBits>, limit: int) -> bool {
    forall |i: int| 0 <= i < limit ==> (#[trigger] samples[i]).value.is_some()
}

pub open spec fn measured_rejected_series_prefix(
    samples: Seq<RejectedSampleBits>, encoded: Seq<[String; 2]>, length: int,
) -> bool {
    &&& encoded.len() == length
    &&& measured_samples_present(samples, length)
    &&& forall |i: int| 0 <= i < length ==> measured_rejected_pair(samples[i], #[trigger] encoded[i])
}

pub open spec fn measured_rejected_series_rule(
    samples: Seq<RejectedSampleBits>, encoded: Option<Vec<[String; 2]>>,
) -> bool {
    &&& encoded.is_some() == measured_samples_present(samples, samples.len() as int)
    &&& encoded matches Some(row)
        ==> measured_rejected_series_prefix(samples, row@, samples.len() as int)
}

pub open spec fn measured_series_present(series: Seq<Vec<RejectedSampleBits>>, limit: int) -> bool {
    forall |i: int| 0 <= i < limit
        ==> measured_samples_present((#[trigger] series[i])@, series[i]@.len() as int)
}

pub open spec fn measured_rejected_sample_prefix(
    series: Seq<Vec<RejectedSampleBits>>, encoded: Seq<Vec<[String; 2]>>, length: int,
) -> bool {
    &&& encoded.len() == length
    &&& measured_series_present(series, length)
    &&& forall |i: int| 0 <= i < length
        ==> measured_rejected_series_prefix(series[i]@, (#[trigger] encoded[i])@, series[i]@.len() as int)
}

pub open spec fn measured_rejected_sample_bits_rule(
    series: Seq<Vec<RejectedSampleBits>>, encoded: Option<Vec<Vec<[String; 2]>>>,
) -> bool {
    &&& encoded.is_some() == measured_series_present(series, series.len() as int)
    &&& encoded matches Some(rows)
        ==> measured_rejected_sample_prefix(series, rows@, series.len() as int)
}

}
