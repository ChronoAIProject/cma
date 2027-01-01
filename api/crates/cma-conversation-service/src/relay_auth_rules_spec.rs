verus! {

pub open spec fn relay_proof_expiry_rule(now: u64, result: Option<u64>) -> bool {
    match result {
        Some(expires) => expires as nat == now as nat + 10,
        None => now as nat + 10 > u64::MAX as nat,
    }
}

pub open spec fn relay_proof_fresh_rule<Error>(observed: Result<u64, Error>, expires: u64, result: bool) -> bool {
    result <==> (observed matches Ok(now) && (now as nat) < expires as nat <= now as nat + 10)
}

pub open spec fn relay_keep_nonce_rule(now: u64, expires: u64, result: bool) -> bool {
    result <==> now < expires
}

pub open spec fn relay_admit_nonce_rule(
    count: usize, retained: Option<bool>, result: NonceAdmission,
) -> bool {
    match result {
        NonceAdmission::Full => count >= 8192,
        NonceAdmission::CheckRetained => count < 8192 && retained is None,
        NonceAdmission::Replay => count < 8192 && retained == Some(true),
        NonceAdmission::Accept => count < 8192 && retained == Some(false),
    }
}

pub open spec fn relay_unique_receipt_rule(headers: usize, result: bool) -> bool {
    result <==> headers == 1
}

pub open spec fn relay_ignore_default_accept_rule(
    name: &str, values: usize, value: Option<&[u8]>, result: bool,
) -> bool {
    result <==> name@ == "accept"@ && values == 1 && (value matches Some(bytes) && bytes@.len() == 3 && (bytes@[0], bytes@[1], bytes@[2]) == (42u8, 47u8, 42u8))
}

pub open spec fn relay_nonce_plan_rule(
    file_read: bool, settings: Option<bool>, writer_enabled: bool, write: Option<bool>, result: RelayNoncePlan,
) -> bool {
    let reached_write = !file_read && settings == Some(false) && writer_enabled;
    match result {
        RelayNoncePlan::FileRead => file_read,
        RelayNoncePlan::CheckSettings => !file_read && settings is None,
        RelayNoncePlan::Settings => !file_read && settings == Some(true),
        RelayNoncePlan::CheckWrite => reached_write && write is None,
        RelayNoncePlan::FileWrite => reached_write && write == Some(true),
        RelayNoncePlan::Ordinary => !file_read && settings == Some(false)
            && (!writer_enabled || write == Some(false)),
    }
}

pub open spec fn relay_nonce_prefix_rule(nonce: &[u8], prefix: &[u8], result: bool) -> bool {
    result <==> prefix.len() <= nonce.len()
        && (forall |i: int| 0 <= i < prefix.len() ==> #[trigger] prefix@[i] == nonce@[i])
}


pub open spec fn relay_request_id_rule<Id>(normalized: Option<Id>, result: RelayRequestId<Id>) -> bool {
    match result {
        RelayRequestId::Keep(id) => normalized == Some(id),
        RelayRequestId::Generate => normalized is None,
    }
}

}
