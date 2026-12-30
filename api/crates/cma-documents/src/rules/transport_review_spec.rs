verus! {
pub open spec fn storage_scope_result(read_only: bool, result: &str) -> bool {
    result@ == if read_only { "proxy object:read object:download"@ }
        else { "proxy object:create object:read object:download"@ }
}

pub open spec fn storage_retry_status_result(status: u16, result: bool) -> bool {
    result == (502 <= status <= 504)
}

pub open spec fn storage_retry_transport_result(connect: bool, timeout: bool, request: bool, body: bool, result: bool) -> bool {
    result == ([connect, timeout, request, body]@.contains(true))
}

pub open spec fn storage_get_jitter_result(random: u64, result: u64) -> bool {
    &&& 100 <= result <= 300
    &&& (result as int - 100) == random as int % 201
}

pub open spec fn storage_announced_length_result(length: Option<u64>, limit: u64, result: Result<(), DocumentError>) -> bool {
    let fits = length is None || length->Some_0 <= limit;
    result == if fits { Ok(()) } else { Err(DocumentError::Corrupt) }
}

pub open spec fn storage_budget_result(
    now_to_deadline: Ordering, result: Result<(), DocumentError>,
) -> bool {
    result == if now_to_deadline is Less { Ok(()) } else { Err(DocumentError::Unavailable) }
}

pub open spec fn storage_bucket_prefix_result(path: Seq<u8>, result: Option<usize>) -> bool {
    let suffix = seq![b'/', b'o', b'b', b'j', b'e', b'c', b't', b's'];
    let matches = path.len() >= suffix.len() && path.skip(path.len() as int - suffix.len()) == suffix;
    &&& ((result is Some) <==> matches)
    &&& (result is Some ==> result->Some_0 + suffix.len() == path.len())
}

pub open spec fn maintenance_admission_result(enabled: bool, valid: bool, result: Result<(), DocumentError>) -> bool {
    &&& (result == Err(DocumentError::Unavailable)) == !enabled
    &&& (result == Err(DocumentError::Invalid)) == (enabled && !valid)
    &&& (result == Ok(())) == (enabled && valid)
}

pub open spec fn token_next_generation_result(generation: u64, result: Result<u64, DocumentError>) -> bool {
    &&& (result is Ok) == (generation < u64::MAX)
    &&& result is Ok ==> result->Ok_0 as int == generation as int + 1
    &&& generation == u64::MAX ==> result == Err(DocumentError::Unavailable)
}

pub open spec fn token_failed_refresh_result(failures: u32, result: (u32, u64)) -> bool {
    &&& result.0 as int == if failures < 4 { failures as int + 1 } else { 5 }
    &&& result.1 as int == if result.0 == 5 { 30 }
        else { seq![0int, 2, 4, 8, 16][result.0 as int] }
}

pub open spec fn upload_digest_suffix_result(key: Seq<u8>, digest: Seq<u8>, result: bool) -> bool {
    let start = key.len() as int - digest.len() as int - 4;
    let end = key.len() as int - 3;
    result == (start >= 0 && key[start] == b'/'
        && key.subrange(start + 1, end) =~= digest
        && key[end] == b'.' && key[end + 1] == b'm' && key[end + 2] == b'd')
}

pub open spec fn object_route_result(write: Option<(u64,bool)>, result: ObjectRoute) -> bool {
    &&& (result is Download) == (write is None)
    &&& match (write, result) {
        (Some((g, f)), ObjectRoute::Upload { fenced, generation, recreate }) => {
            fenced == f && generation == g && recreate == (g > 1)
        },
        (None, _) => true,
        _ => false,
    }
}

pub open spec fn token_refresh_outcome_result<T>(
    exchange: Result<T, DocumentError>,
    generation: u64,
    failures: u32,
    result: TokenRefresh<T>,
) -> bool {
    let replace = exchange is Ok && generation < u64::MAX;
    match result {
        TokenRefresh::Replace { value, generation: next, failures: next_failures } => {
            replace && value == exchange->Ok_0 && next as int == generation as int + 1 && next_failures == 0
        }
        TokenRefresh::Keep { error, failures: next_failures, delay_seconds } => {
            !replace && error == (if exchange is Err { exchange->Err_0 } else { DocumentError::Unavailable })
                && token_failed_refresh_result(failures, (next_failures, delay_seconds))
        }
    }
}
}
