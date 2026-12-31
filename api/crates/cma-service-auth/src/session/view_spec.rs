verus! {

pub open spec fn session_path_rule(path: &str) -> bool {
    path@ == "/auth/session"@
}

pub open spec fn session_view_rule(
    subject: &str,
    permissions: &[String],
    expires_at: u64,
    result: SessionView<'_>,
) -> bool {
    result.authenticated
        && result.subject@ == subject@
        && result.permissions@ == permissions@
        && result.expires_at == expires_at
}

}
