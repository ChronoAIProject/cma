pub(super) fn bypasses_ambient_auth(path: &str) -> bool {
    // Recovery routes validate their own authority without requiring an old login.
    if matches!(
        path,
        "/auth/signup-options"
            | "/auth/login"
            | "/auth/callback"
            | super::super::service_authorization::CALLBACK_PATH
            | "/auth/logout"
            | "/.well-known/agent-card.json"
    ) {
        return true;
    }
    let Some(path) = path.strip_prefix('/') else {
        return false;
    };
    let entry = path.split('/').collect::<Vec<_>>();
    matches!(
        entry.as_slice(),
        ["api", "v1", "triggers", "public", public_id]
            | ["api", "v1", "triggers", "public", public_id, "badge.svg"]
            | ["api", "v1", "triggers", "public", public_id, "entry-intent"]
            if !public_id.is_empty()
    ) || matches!(
        entry.as_slice(),
        ["api", "v1", "triggers", "public", public_id, "open", placement_id]
            if !public_id.is_empty() && !placement_id.is_empty()
    )
}
