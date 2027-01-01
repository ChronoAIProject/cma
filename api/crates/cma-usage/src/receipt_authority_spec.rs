verus! {

pub open spec fn receipt_scope_rule(
    enabled: bool, admin: bool, principal: &str, sandbox: &str,
    result: &Result<AllocationReceiptKey<'_>>,
) -> bool {
    match result {
        Ok(key) => {
            &&& enabled
            &&& key.sandbox@ == sandbox@
            &&& ((key.owner is None) <==> admin)
            &&& (key.owner matches Some(value) ==> value@ == principal@)
        }
        Err(error) => !enabled && error is ReceiptsDisabled,
    }
}

pub open spec fn retained_receipt_owner_rule(
    retained: &str, live: LiveReceiptOwner<'_>, result: &Result<&str>,
) -> bool {
    let recognized = live is Absent || (live matches LiveReceiptOwner::Owner(owner) && owner@ == retained@);
    match result {
        Ok(owner) => recognized && owner@ == retained@,
        Err(error) => !recognized && error is NotFound,
    }
}

}
