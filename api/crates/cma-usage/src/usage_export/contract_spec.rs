use vstd::prelude::*;

verus! {

pub open spec fn receipt_decision_rule(
    accepted: Option<u64>, identity_matches: bool, sequence: Option<u64>, event_sequence: u64,
    digest_matches: bool, produced_at: u64, latest: u128, result: Result<(), TransportError>,
) -> bool {
    let bound_sequence = identity_matches && sequence == Some(event_sequence);
    let malformed = accepted.is_none() || (identity_matches && sequence.is_none());
    let custody = bound_sequence && digest_matches
        && (accepted matches Some(at) && produced_at <= at && at as u128 <= latest);
    &&& (result == Ok(()) <==> custody)
    &&& (result == Err(TransportError::Invalid) <==> malformed)
    &&& (result == Err(TransportError::Conflict) <==> !malformed && !custody)
}

pub open spec fn completeness_custody_rule(
    id_matches: bool, digest_matches: bool, persisted: bool, receipt_id_valid: bool,
    accepted: Option<u64>, result: bool,
) -> bool {
    result <==> id_matches && digest_matches && persisted && receipt_id_valid
        && (accepted matches Some(at) && at > 0)
}

pub open spec fn cursor_header_rule(
    stream_matches: bool, stream_valid: bool, validated: u64, contiguous: u64, high: u64,
    custody_valid: Option<bool>, validation_valid: Option<bool>, same_head: bool,
    ranges: usize, result: bool,
) -> bool {
    result <==> stream_matches && stream_valid && validated <= contiguous <= high
        && custody_valid == (if contiguous == 0 { None } else { Some(true) })
        && validation_valid == (if validated == 0 { None } else { Some(true) })
        && (validated == contiguous ==> same_head)
        && ranges <= 512
}

pub open spec fn missing_range_rule(
    previous: u64, first: u64, last: u64, high: u64, result: bool,
) -> bool {
    result <==> previous < first <= last <= high
}

pub open spec fn retry_delay_rule(
    generation: i64, retry_after: Option<u64>, jitter: u8, seconds: u64,
) -> bool {
    let exponent = if 1 <= generation <= 8 { (generation as int - 1) as nat } else { 8nat };
    let backoff = 5 * vstd::arithmetic::power::pow(2, exponent) + jitter as int % 5;
    let server = retry_after.unwrap_or(0) as int;
    &&& 5 <= seconds <= 3600
    &&& (server >= 3600 ==> seconds == 3600)
    &&& (server < 3600 ==> seconds as int == if server >= backoff { server } else { backoff })
}

pub proof fn retry_backoff(exponent: u32)
    requires exponent <= 8,
    ensures vstd::arithmetic::power::pow(2, exponent as nat) ==
        match exponent {
            0 => 1int, 1 => 2int, 2 => 4int, 3 => 8int, 4 => 16int, 5 => 32int, 6 => 64int, 7 => 128int, _ => 256int,
        },
{
    reveal_with_fuel(vstd::arithmetic::power::pow, 10);
}

pub open spec fn signed_storage_rule(value: u64, result: Result<i64, EvidenceError>) -> bool {
    match result {
        Ok(signed) => signed as int == value as int,
        Err(reason) => reason == EvidenceError::Corrupt && value > i64::MAX,
    }
}

pub open spec fn allocated_binding_rule(
    running: bool, retains_home: bool, runtime: bool, home: bool, result: bool,
) -> bool {
    !result <==> (running && !runtime) || (retains_home && !home)
}

pub open spec fn allocated_sequence_rule(
    sequence: u64, cutoff: u64, now: u64, result: Result<u64, EvidenceError>,
) -> bool {
    match result {
        Ok(next) => now >= cutoff && next <= i64::MAX && next as int == sequence as int + 1,
        Err(reason) => reason == EvidenceError::Corrupt && (now < cutoff || sequence >= i64::MAX),
    }
}

pub open spec fn evidence_millis_rule(seconds: u64, result: Result<u64, EvidenceError>) -> bool {
    let millis = seconds as int * 1000;
    match result {
        Ok(actual) => actual as int == millis && actual <= i64::MAX,
        Err(reason) => reason == EvidenceError::Corrupt && millis > i64::MAX,
    }
}

pub open spec fn cursor_token_rule(token_len: Option<usize>, result: bool) -> bool {
    result <==> token_len.is_none() || (token_len matches Some(len) && 1 <= len <= 4096)
}

pub open spec fn outbox_envelope_rule(payload_len: usize, format: bool, shadow: bool, result: bool) -> bool {
    !result <==> payload_len == 0 || payload_len > 524_288 || !format || !shadow
}

pub open spec fn outbox_binding_rule(
    format: bool, sequence: u64, same_event: bool, same_stream: bool, same_sequence: bool,
    same_digest: bool, same_owner: bool, same_sandbox: bool, result: bool,
) -> bool {
    let envelope = format && sequence != 0;
    let position = same_event && same_stream && same_sequence;
    let attribution = same_owner && same_sandbox;
    result <==> envelope && position && same_digest && attribution
}

pub open spec fn retained_stream_rule(stream: RetainedStream, result: bool) -> bool {
    let time_ordered = stream.created <= stream.tracking_start <= stream.capture_start <= stream.last_ended
        && stream.last_ended as int * 1000 <= i64::MAX;
    let revision_ordered = 0 < stream.first_revision <= stream.last_revision <= i64::MAX;
    let head = stream.previous_digest_valid == if stream.sequence == 0 { None } else { Some(true) };
    let projection = match stream.projected_revision {
        None => true,
        Some(revision) => stream.first_revision <= revision <= stream.last_revision && stream.sequence >= 2,
    };
    result <==> time_ordered && revision_ordered && head && stream.sequence <= i64::MAX && projection
}

}
