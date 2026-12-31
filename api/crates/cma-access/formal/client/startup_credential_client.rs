use cma_access::startup_credential::{
    startup_credential_access, StartupCredentialAccess, StartupCredentialKey,
};
use vstd::prelude::*;

verus! {

pub fn check_startup_credential_access(
    delivered: bool, current: Option<StartupCredentialKey<'_>>,
    pending: Option<StartupCredentialKey<'_>>, head: u64, now: Option<u64>,
    requested_fence: Option<u64>, active_fence: Option<u64>,
) {
    let decision = startup_credential_access(
        delivered, current, pending, head, now, requested_fence, active_fence,
    );
    let ghost current_live = match (current, now) {
        (Some(key), Some(time)) => key.expires_at matches Some(expires) && expires > time,
        (Some(key), None) => key.expires_at.is_some(),
        _ => false,
    };
    let ghost replacement = match (current, pending, requested_fence, active_fence) {
        (Some(prev), Some(next), Some(requested), Some(held)) => {
            let live = match (next.expires_at, now) {
                (Some(end), Some(time)) => end > time,
                (Some(_), None) => true,
                _ => false,
            };
            live && prev.provider_key_id@ != next.provider_key_id@ && prev.generation < head
                && next.generation == head && requested > 0 && requested == held
        },
        _ => false,
    };
    assert((decision is Wait) == (delivered && current_live && replacement)); // checks startup_credential_access_rule with startup_credential_client::check_startup_credential_access in startup_credential::only_the_live_numbered_open_waits_for_replacement
    assert((decision is Enroll) == (delivered && current_live && pending.is_none()));
    assert((decision is Refuse) == !(delivered && current_live && (replacement || pending.is_none())));
}

pub fn check_startup_credential_examples() {
    let current = StartupCredentialKey { generation: 1, provider_key_id: "old", expires_at: Some(20) };
    let next = StartupCredentialKey { generation: 2, provider_key_id: "new", expires_at: Some(30) };
    let settled = startup_credential_access(true, Some(current), None, 1, Some(19), None, None);
    let pending = startup_credential_access(true, Some(current), Some(next), 2, Some(19), Some(1), Some(1));
    let stale = startup_credential_access(true, Some(current), Some(next), 2, Some(19), Some(2), Some(1));
    let expired = startup_credential_access(true, Some(current), Some(next), 2, Some(20), Some(1), Some(1));
    proof { reveal_strlit("old"); reveal_strlit("new"); }
    assert(settled == StartupCredentialAccess::Enroll);
    assert(pending == StartupCredentialAccess::Wait);
    assert(stale == StartupCredentialAccess::Refuse);
    assert(expired == StartupCredentialAccess::Refuse);
}

}
