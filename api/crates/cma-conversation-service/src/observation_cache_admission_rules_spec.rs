verus! {

pub open spec fn observation_readiness_rule(
    first: bool,
    second: Option<bool>,
    result: ObservationReadiness,
) -> bool {
    match result {
        ObservationReadiness::Refused => !first || second == Some(false),
        ObservationReadiness::InspectSecond => first && second is None,
        ObservationReadiness::Available => first && second == Some(true),
    }
}

pub open spec fn observation_page_admission_rule(
    bytes: usize,
    limit: usize,
    entries: usize,
    live: Option<bool>,
    ready: Option<bool>,
    result: SourcePageAdmission,
) -> bool {
    let bounded = bytes <= limit && entries <= 201;
    match result {
        SourcePageAdmission::Skip => !bounded || live == Some(false)
            || (live == Some(true) && ready == Some(false)),
        SourcePageAdmission::InspectLease => bounded && live is None,
        SourcePageAdmission::InspectStore => bounded && live == Some(true) && ready is None,
        SourcePageAdmission::Insert => bounded && live == Some(true) && ready == Some(true),
    }
}

pub open spec fn observation_window_admission_rule(
    bytes: usize,
    limit: usize,
    live: Option<bool>,
    ready: Option<bool>,
    result: ObservationOutputAdmission,
) -> bool {
    match result {
        ObservationOutputAdmission::Skip => bytes > limit || live == Some(false)
            || (live == Some(true) && ready == Some(false)),
        ObservationOutputAdmission::InspectLease => bytes <= limit && live is None,
        ObservationOutputAdmission::InspectStore => bytes <= limit && live == Some(true) && ready is None,
        ObservationOutputAdmission::Encode => false,
        ObservationOutputAdmission::Insert => bytes <= limit && live == Some(true) && ready == Some(true),
    }
}

pub open spec fn observation_memo_admission_rule(
    live: bool,
    ready: Option<bool>,
    bytes: Option<usize>,
    limit: usize,
    result: ObservationOutputAdmission,
) -> bool {
    match result {
        ObservationOutputAdmission::Skip => !live || ready == Some(false)
            || (ready == Some(true) && (bytes matches Some(n) && n > limit)),
        ObservationOutputAdmission::InspectLease => false,
        ObservationOutputAdmission::InspectStore => live && ready is None,
        ObservationOutputAdmission::Encode => live && ready == Some(true) && bytes is None,
        ObservationOutputAdmission::Insert => live && ready == Some(true)
            && (bytes matches Some(n) && n <= limit),
    }
}

pub open spec fn observation_page_read_rule<Page>(
    key: Option<&[u8]>,
    observed: &Option<Option<Page>>,
    step: &ObservationPageRead<'_, Page>,
) -> bool {
    match step {
        ObservationPageRead::Lookup(bytes) => key == Some(*bytes) && observed is None,
        ObservationPageRead::Cached(page) => key is Some && (observed matches Some(Some(found)) && page == found),
        ObservationPageRead::Load => key is None || observed is Some && observed->Some_0 is None,
    }
}

#[verifier::prophetic]
pub open spec fn encoded_reply<'a, Row, Error, F: Fn(&'a Row) -> Result<usize, Error>>(
    row: &'a Row, encode: F,
) -> Result<usize, Error> {
    choose |reply: Result<usize, Error>| encode.ensures((row,), reply)
}

#[verifier::prophetic]
pub open spec fn source_page_weight_answers<'a, Row, Error, F: Fn(&'a Row) -> Result<usize, Error>>(
    rows: &'a [Row], encode: F,
) -> bool {
    &&& forall |i: int| 0 <= i < rows.len() ==> #[trigger] encode.requires((&rows@[i],))
    &&& forall |i: int| 0 <= i < rows.len() ==> encode.ensures((&rows@[i],), #[trigger] encoded_reply(&rows@[i], encode))
    &&& forall |i: int, a: Result<usize, Error>, b: Result<usize, Error>|
        #![trigger encode.ensures((&rows@[i],), a), encode.ensures((&rows@[i],), b)]
        0 <= i < rows.len() && encode.ensures((&rows@[i],), a) && encode.ensures((&rows@[i],), b) ==> a == b
}

pub open spec fn page_weight_step(previous: usize, size: usize) -> usize {
    let sum = previous as int + size;
    if sum > usize::MAX as int {
        (sum - (usize::MAX as int + 1)) as usize
    } else {
        sum as usize
    }
}

#[verifier::prophetic]
pub open spec fn encoded_prefix_weight<'a, Row, Error, F: Fn(&'a Row) -> Result<usize, Error>>(
    rows: &'a [Row], encode: F, count: usize,
) -> usize
    decreases count
{
    if count == 0 {
        0
    } else {
        let previous = encoded_prefix_weight(rows, encode, (count - 1) as usize);
        match encoded_reply(&rows@[(count - 1) as int], encode) {
            Ok(size) => page_weight_step(previous, size),
            Err(_) => previous
        }
    }
}

#[verifier::prophetic]
pub open spec fn source_page_first_encoding_error<'a, Row, Error, F: Fn(&'a Row) -> Result<usize, Error>>(
    rows: &'a [Row], encode: F, index: int, error: &Error,
) -> bool {
    &&& 0 <= index < rows.len()
    &&& encoded_reply(&rows@[index], encode) matches Err(found) && found == *error
    &&& forall |i: int| 0 <= i < index ==> #[trigger] encoded_reply(&rows@[i], encode) is Ok
}

#[verifier::prophetic]
pub open spec fn source_page_weight_rule<'a, Row, Error, F: Fn(&'a Row) -> Result<usize, Error>>(
    rows: &'a [Row], encode: F, out: &Result<usize, Error>,
) -> bool {
    match out {
        Ok(bytes) => *bytes == encoded_prefix_weight(rows, encode, rows.len())
            && forall |i: int| 0 <= i < rows.len() ==> #[trigger] encoded_reply(&rows@[i], encode) is Ok,
        Err(error) => exists |i: int| #[trigger] source_page_first_encoding_error(rows, encode, i, error),
    }
}

#[verifier::prophetic]
pub open spec fn source_page_overflow_ready<F: Fn(usize, usize)>(overflow: F) -> bool {
    forall |total: usize, size: usize| #[trigger] overflow.requires((total, size))
}


pub open spec fn observation_fold_memo_key_rule(
    name: &[u8], fingerprint: &[u8; 32], key: &Vec<u8>,
) -> bool {
    key@ == seq![3u8] + name@ + fingerprint@
}

pub open spec fn observation_fold_memo_update_rule<Value>(
    observed: &Option<(Value, usize)>, update: &ObservationFoldMemo<Value>,
) -> bool {
    match update {
        ObservationFoldMemo::Keep => observed is None,
        ObservationFoldMemo::Record(value, weight) =>
            observed matches Some((returned, size)) && value == returned && weight == size,
    }
}

}
