verus! {

pub open spec fn storage_transport_result(enabled: bool, result: StorageTransport) -> bool {
    (result is Resilient) <==> enabled
}

pub open spec fn storage_deadline_result(sample: Ordering, result: Result<(), DocumentError>) -> bool {
    result == if sample is Less { Ok(()) } else { Err(DocumentError::Unavailable) }
}

pub open spec fn storage_http_success_result(status: u16, result: bool) -> bool {
    result == (status / 100 == 2)
}

pub open spec fn storage_http_outcome_result(
    transport: StorageTransport, state: CredentialReplay, status: u16, result: StorageHttpOutcome,
) -> bool {
    &&& (result is Accept) <==> status / 100 == 2
    &&& (result == StorageHttpOutcome::Refresh(CredentialReplay::Used)) <==> (state is Available && status == 401)
    &&& (result is Refuse) <==> (status / 100 != 2 && (state is Used || status != 401))
    &&& match result {
        StorageHttpOutcome::Refuse { error, retryable } => {
            error == DocumentError::Unavailable
                && (retryable <==> transport is Resilient && 502 <= status <= 504)
        },
        _ => true,
    }
}

pub open spec fn legacy_attempts_result(result: [CredentialReplay; 2]) -> bool {
    result@ =~= seq![CredentialReplay::Available, CredentialReplay::Used]
}

pub open spec fn fenced_delete_status_result(status: u16, result: bool) -> bool {
    result <==> status == 200
}

pub open spec fn bucket_reply_result(has_error: bool, result: Result<(), DocumentError>) -> bool {
    result == if has_error { Err(DocumentError::Corrupt) } else { Ok(()) }
}

pub open spec fn bucket_page_result(
    retained: Seq<String>, result: Result<(Vec<String>, Option<String>), DocumentError>,
) -> bool {
    let continues = retained.len() > 256;
    let fits = !continues || vstd::utf8::encode_utf8(retained[255]@).len() <= 4096;
    &&& (result == Err(DocumentError::Corrupt)) <==> !fits
    &&& (result is Ok) <==> fits
    &&& result is Ok ==> {
        let page = result->Ok_0;
        &&& page.0@ == retained.take(if continues { 256 } else { retained.len() as int })
        &&& (page.1 is Some) <==> continues
        &&& continues ==> page.1->Some_0@ == retained[255]@
    }
}

pub open spec fn retry_field_result(status: u16, header: Option<&[u8]>, result: RetryField) -> bool {
    let present = status == 429 && header is Some;
    let bytes = header->Some_0@;
    let has_other_byte = exists |i: int| 0 <= i < bytes.len()
        && (#[trigger] bytes[i] < 48 || bytes[i] > 57);
    let decimal = present && bytes.len() > 0 && !has_other_byte;
    &&& (result is Ignore) <==> !present
    &&& (result is Date) <==> present && !decimal
    &&& (result is Seconds) <==> decimal
}

pub open spec fn retry_date_nanos_result(delta: Result<u128, ()>, result: u128) -> bool {
    &&& delta is Err ==> result == 0
    &&& delta is Ok ==> result == delta->Ok_0
}

pub open spec fn storage_cache_decision_result(
    remaining: Option<u128>, lifetime: u64, flight: bool, sample: Ordering, result: Result<(bool, bool), DocumentError>,
) -> bool {
    let usable = remaining is Some && remaining->Some_0 > 60_000_000_000;
    let start = !flight && !(sample is Less)
        && (!usable || 5 * (remaining->Some_0 as int) < (lifetime as int) * 1_000_000_000);
    result == if !usable && !flight && sample is Less { Err(DocumentError::Unavailable) }
        else { Ok((usable, start)) }
}

pub open spec fn jitter_millis_result(millis: u128, result: u64) -> bool {
    &&& result as u128 <= millis
    &&& (result as u128 == millis || result == u64::MAX)
}

}
