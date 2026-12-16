//! Bounded provider receipts for repeated personal status reads.
use std::collections::HashMap;
use std::hash::Hash;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use layer2_core::Capability;
use tokio::time::Instant;

use super::{
    identity::VerifiedSubject, identity_lifetime, permissions::PermissionEvidence, AuthState,
};

const MAX_AGE: Duration = Duration::from_secs(30);
const CAPACITY: usize = 256;

pub(super) fn eligible(method: &str, route: &str, query: Option<&str>) -> bool {
    method == "GET"
        && matches!(
            route,
            "/api/v1/sandboxes/{id}"
                | "/api/v1/agent-lifecycle/{id}"
                | "/api/v1/agents/{id}"
                | "/api/v1/agents/{id}/transcript"
                | "/api/v2/agents/{agent_id}/queued-inputs"
                | "/api/v2/agents/{agent_id}/responses/{response_id}/controls"
                | "/api/v2/agents/{agent_id}/events/head"
                | "/api/v2/commands/{command_id}"
        )
        && !query.is_some_and(|q| {
            url::form_urlencoded::parse(q.as_bytes())
                .any(|(k, _)| matches!(k.as_ref(), "organization" | "shared"))
        })
}

pub(super) struct Receipts<K>(Mutex<HashMap<K, (Instant, Arc<VerifiedSubject>)>>);

impl<K> Default for Receipts<K> {
    fn default() -> Self {
        Self(Mutex::default())
    }
}

impl<K: Eq + Hash> Receipts<K> {
    pub(super) fn get(&self, auth: &AuthState, key: &K) -> Option<Arc<VerifiedSubject>> {
        let (deadline, evidence) = self.0.lock().ok()?.get(key)?.clone();
        // Revalidate the original credential clock and revocation epoch on every hit.
        (Instant::now() < deadline && identity_lifetime::current(auth, &evidence))
            .then_some(evidence)
    }

    pub(super) fn remember(
        &self,
        auth: &AuthState,
        key: K,
        started: Instant,
        verified: &Arc<VerifiedSubject>,
    ) {
        let deadline = started + MAX_AGE;
        let now = Instant::now();
        if now >= deadline
            || identity_lifetime::relay_expiry(verified, SystemTime::now()).is_none()
            || !identity_lifetime::current(auth, verified)
        {
            return;
        }
        let PermissionEvidence::Active(names) = &verified.permissions else {
            return;
        };
        let grants = crate::permissions::capabilities_from_permissions(names);
        if !grants.allows(Capability::UseOwnSandboxes)
            || grants.allows(Capability::ReadAllSandboxes)
            || grants.allows(Capability::ControlAnySandbox)
            || grants.allows(Capability::ConfigurePlatform)
        {
            return;
        }
        let Ok(mut entries) = self.0.lock() else {
            return;
        };
        if entries.len() >= CAPACITY {
            entries.retain(|_, (until, _)| *until > now);
        }
        if entries.len() < CAPACITY || entries.contains_key(&key) {
            entries.insert(key, (deadline, verified.clone()));
        }
    }

    pub(super) fn forget(&self, key: &K) {
        if let Ok(mut entries) = self.0.lock() {
            entries.remove(key);
        }
    }
}
