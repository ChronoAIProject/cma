//! Stateless owner review. All link fields are public selectors. A digest only
//! detects a changed selection, and never substitutes for a permission check.
use super::*;

use layer1_public::rest::repository_connection_facts::ConnectionTarget;
use layer2_core::Caller;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

pub const START_PATH: &str = "/auth/service-authorization/start";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OwnerLink {
    target: String,
    purpose: Option<String>,
    scope: String,
}

pub struct ServiceScope {
    // Pinned provider identity and validated public slug, by required service.
    pub(super) services: BTreeMap<ServiceId, (String, String)>,
    pub(super) missing: BTreeSet<ServiceId>,
    pub(super) unsupported: bool,
}

fn fingerprint(value: impl Serialize) -> String {
    let bytes = serde_json::to_vec(&value).expect("string service identifiers serialize");
    format!("{:x}", Sha256::digest(bytes))
}

impl ServiceScope {
    fn status(&self) -> &'static str {
        if self.unsupported {
            "unknown"
        } else if self.missing.is_empty() {
            "authorized"
        } else {
            "authorization_required"
        }
    }
}

async fn inspect(
    auth: &AuthState,
    required: &BTreeSet<ServiceId>,
    token: &SecretValue,
) -> Option<ServiceScope> {
    let provider = auth.service_authorization.as_ref()?;
    provider_evidence(
        "required_grant",
        provider.scope_with_token(auth, required, token),
    )
    .await
    .filter(|scope| {
        !required.is_empty()
            && scope.services.keys().eq(required.iter())
            && scope.missing.is_subset(required)
    })
}

impl OwnerLink {
    pub fn new(target: &ConnectionTarget, catalog: bool) -> Result<Self, RecoveryError> {
        Ok(Self {
            target: serde_json::to_string(target).map_err(|_| RecoveryError::Invalid)?,
            purpose: catalog.then(|| "skill_catalog".into()),
            scope: String::new(),
        })
    }

    pub fn selection(&self) -> Result<(ConnectionTarget, bool), RecoveryError> {
        if self.scope.len() != 64
            || self
                .purpose
                .as_deref()
                .is_some_and(|v| v != "skill_catalog")
        {
            return Err(RecoveryError::Invalid);
        }
        let target = serde_json::from_str(&self.target).map_err(|_| RecoveryError::Invalid)?;
        Ok((target, self.purpose.is_some()))
    }

    fn revision(&self, owner: &SubjectId, scope: &ServiceScope) -> String {
        fingerprint((owner, &self.target, &self.purpose, &scope.services))
    }

    fn url(
        &self,
        auth: &AuthState,
        owner: &SubjectId,
        scope: &ServiceScope,
    ) -> Result<Url, RecoveryError> {
        let AuthMode::Provider { public_url, .. } = &auth.mode else {
            return Err(RecoveryError::Disabled);
        };
        let mut url = Url::parse(public_url).map_err(|_| RecoveryError::Unknown)?;
        if url.scheme() != "https"
            || url.path() != "/"
            || url.origin().ascii_serialization() != public_url.trim_end_matches('/')
        {
            return Err(RecoveryError::Unknown);
        }
        url.set_path(START_PATH);
        url.query_pairs_mut()
            .append_pair("target", &self.target)
            .append_pair("scope", &self.revision(owner, scope));
        if let Some(purpose) = &self.purpose {
            url.query_pairs_mut().append_pair("purpose", purpose);
        }
        // Leave room for the method and HTTP version on an 8 KiB request line.
        if url.as_str().len() > 7500 {
            return Err(RecoveryError::Invalid);
        }
        Ok(url)
    }

    pub async fn for_key(
        &self,
        auth: &AuthState,
        reader: &KeyReader,
        headers: &HeaderMap,
        caller: &Caller,
        required: &BTreeSet<ServiceId>,
        previous: Option<&str>,
    ) -> Result<Response, RecoveryError> {
        if required.is_empty() {
            return Err(RecoveryError::Changed);
        }
        let scope = reader
            .read(auth, headers, caller, |token| async move {
                inspect(auth, required, &token).await
            })
            .await?
            .ok_or(RecoveryError::Unknown)?;
        let url = self.url(auth, &caller.subject, &scope)?;
        if previous.is_some_and(|prior| prior != url.as_str()) {
            return Err(RecoveryError::Changed);
        }
        Ok((
            [(header::CACHE_CONTROL, "private, no-store")],
            Json(serde_json::json!({
                "status":scope.status(), "owner_url":url.as_str(),
            })),
        )
            .into_response())
    }
}
