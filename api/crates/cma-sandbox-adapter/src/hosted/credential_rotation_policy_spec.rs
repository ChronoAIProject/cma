verus! {

pub open spec fn credential_inspection_rule<T>(route: &Option<T>, result: Option<&T>) -> bool {
    match route {
        None => result is None,
        Some(original) => result == Some(original),
    }
}

pub open spec fn credential_route_rule(scoped: bool, exact_route: bool, repository_scope: bool, allowed: bool) -> bool {
    allowed == (exact_route && (scoped ==> repository_scope))
}

pub open spec fn credential_receipt_rule(
    expected: (u64, &str),
    observed: (u64, &str),
    installed: bool,
    result: CredentialReceiptDisposition,
) -> bool {
    let matches = expected.0 == observed.0 && expected.1@ == observed.1@;
    match result {
        CredentialReceiptDisposition::AuthorityMismatch => !matches,
        CredentialReceiptDisposition::NotInstalled => matches && !installed,
        CredentialReceiptDisposition::Installed => matches && installed,
    }
}

}
