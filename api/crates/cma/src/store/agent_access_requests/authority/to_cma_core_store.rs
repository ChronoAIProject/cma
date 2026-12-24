//! Definitions that move to `cma-core-store`.

use super::*;

pub(in super::super) fn valid_owner_authorization(value: &AgentAuthorizationRevision) -> bool {
    if value.policy_revision == 0
        || value.grant_revision.is_some()
        || value.replay_principal.is_some()
        || value.authority_id.chars().any(char::is_control)
    {
        return false;
    }
    if let Some(id) = value.authority_id.strip_prefix("personal:") {
        return !id.is_empty();
    }
    value
        .authority_id
        .strip_prefix("owner-api:")
        .and_then(|id| id.split_once(':'))
        .is_some_and(|(id, expiry)| {
            id.len() == 64
                && id
                    .bytes()
                    .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
                && expiry.parse::<u64>().is_ok_and(|seconds| seconds > 0)
        })
}
