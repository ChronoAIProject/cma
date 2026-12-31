#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("view_spec.rs");

/// Rule — Serve the portal's principal view at the existing session path.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures session_path_rule(result)))]
pub fn session_path() -> &'static str {
    "/auth/session"
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SessionView<'a> {
    pub authenticated: bool,
    pub subject: &'a str,
    pub permissions: &'a [String],
    pub expires_at: u64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures session_view_rule(subject, permissions, expires_at, result)))]
pub fn session_view<'a>(
    subject: &'a str,
    permissions: &'a [String],
    expires_at: u64,
) -> SessionView<'a> {
    SessionView {
        authenticated: true,
        subject,
        permissions,
        expires_at,
    }
}
