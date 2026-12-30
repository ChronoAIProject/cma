verus! {

pub open spec fn destination_hex_byte(byte: u8) -> bool {
    48 <= byte <= 57 || 97 <= byte <= 102
}

pub open spec fn destination_rule(destination: &[u8], accepted: bool) -> bool {
    accepted <==> destination@.len() == 64 && forall |i: int| 0 <= i < 64 ==>
        destination_hex_byte(#[trigger] destination@[i])
}

pub open spec fn producer_custody_rule(
    version: i64, same_destination: bool, forbidden: bool, result: Result<bool, EvidenceError>,
) -> bool {
    match result {
        Ok(hold) => version == 1 && same_destination && hold == forbidden,
        Err(reason) => reason == EvidenceError::Corrupt && (version != 1 || !same_destination),
    }
}

pub open spec fn stream_continuation_rule(
    owner: bool, issuer: bool, retained: StreamWatermark,
    tracking_start: u64, revision: u64, started_at: u64, accepted: bool,
) -> bool {
    !accepted <==> !owner || !issuer || tracking_start != retained.tracking_start
        || revision <= retained.revision || started_at < retained.ended_at
}

pub open spec fn initial_stream_scope_rule(lifecycle_complete: bool, revision: u64, complete: bool) -> bool {
    !complete <==> !lifecycle_complete || revision != 1
}

pub open spec fn capture_continuation_rule(
    previous: Option<PreviousCapture>, revision: u64, started_at: u64, baseline: bool,
    result: (Option<u64>, bool),
) -> bool {
    match previous {
        None => result.0.is_none() && !result.1,
        Some(old) => result.0 == Some(old.revision)
            && (!result.1 <==> revision as int == old.revision as int + 1
                && started_at == old.ended_at && !baseline),
    }
}

}
