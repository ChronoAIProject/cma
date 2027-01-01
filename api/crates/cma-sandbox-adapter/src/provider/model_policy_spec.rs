verus! {

pub open spec fn provider_status_is_running_rule(status: Option<&[u8]>, accepted: bool) -> bool {
    accepted == match status {
        Some(state) => state@.len() == 7
            && (state@[0] == b'r' || state@[0] == b'R')
            && (state@[1] == b'u' || state@[1] == b'U')
            && (state@[2] == b'n' || state@[2] == b'N')
            && (state@[3] == b'n' || state@[3] == b'N')
            && (state@[4] == b'i' || state@[4] == b'I')
            && (state@[5] == b'n' || state@[5] == b'N')
            && (state@[6] == b'g' || state@[6] == b'G'),
        None => false,
    }
}

pub open spec fn provider_http_rejection_rule(status: u16, result: ProviderHttpRejection) -> bool {
    match result {
        ProviderHttpRejection::AtCapacity => status == 429,
        ProviderHttpRejection::Unavailable => status == 404,
        ProviderHttpRejection::Rejected => status != 429 && status != 404,
    }
}

}
