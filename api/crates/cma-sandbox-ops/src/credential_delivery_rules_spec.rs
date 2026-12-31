verus! {
pub open spec fn credential_delivery_page_full_rule(rows: usize, limit: u16, result: bool) -> bool {
    !result <==> (limit == 0 || rows as int != limit as int)
}

pub open spec fn credential_delivery_count_rule(delivered: bool, result: usize) -> bool {
    result <= 1 && (result == 1 <==> delivered)
}

pub open spec fn remember_credential_delivery_error_rule(
    error: CredentialDeliveryError,
    saw_error: bool,
    result: bool,
) -> bool {
    !result <==> (error is Conflict || saw_error)
}
}
