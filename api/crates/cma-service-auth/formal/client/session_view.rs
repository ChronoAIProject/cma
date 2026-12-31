use cma_service_auth::session_view;
use vstd::prelude::*;

verus! {

pub fn check_session_path() {
    let path = cma_service_auth::session_path();
    assert(path@ == "/auth/session"@); // checks session_path_rule as session-path with session_view::check_session_path in browser_session::both_session_views_return_the_exact_admitted_principal
}

pub fn check_authenticated_session_view(subject: &str, permissions: &[String], expires_at: u64) {
    let projected = session_view(subject, permissions, expires_at);
    let current = session_view("fixture-subject", &[], 17);
    let expired = session_view("other-subject", &[], 0);
    assert(projected.authenticated && projected.subject@ == subject@ && projected.permissions@ == permissions@ && projected.expires_at == expires_at && current.expires_at == 17 && expired.expires_at == 0); // checks session_view_rule as session-view with session_view::check_authenticated_session_view in browser_session::both_session_views_return_the_exact_admitted_principal
}

}
