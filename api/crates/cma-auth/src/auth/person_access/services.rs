//! Pre-admission guidance for an existing, restricted provider access.
use axum::response::Response;
use layer2_core::{ServiceId, SubjectId};
use std::{collections::BTreeSet, time::SystemTime};

use crate::{
    auth::{
        keys::{KeyIssuer, KeyIssuerError},
        middleware, oauth_commands,
        owner_renewal_rules::renewal_scope_covers,
        refresh, AuthMode, AuthState,
    },
    person_access::{AfterFetch, Operation, Renewal},
    SubjectAuthState,
};

// formal: core — Compare the selected user connection IDs, never the display names or catalog slugs. | auth::owner_renewal_rules::renewal_scope_covers
fn missing(row: &SubjectAuthState, required: &[String]) -> Option<BTreeSet<String>> {
    let token = &row.usable_tokens(SystemTime::now())?.access_token;
    let claims = oauth_commands::claims(token.expose())?;
    let all = claims["allow_all_services"].as_bool()?;
    let allowed: Vec<String> =
        serde_json::from_value(claims.get("allowed_service_ids")?.clone()).ok()?;
    Some(
        required
            .iter()
            .filter(|id| !renewal_scope_covers(all, std::slice::from_ref(*id), &allowed))
            .cloned()
            .collect(),
    )
}

// formal: no decision — Encode each missing connection as a separate parameter on the configured browser origin.
fn link(base: &str, client: &str, services: &BTreeSet<String>) -> Option<String> {
    if !super::fetch::consent_link(base) || client.is_empty() || services.is_empty() {
        return None;
    }
    let mut url = reqwest::Url::parse(base)
        .ok()?
        .join("/oauth-consent")
        .ok()?;
    {
        let mut query = url.query_pairs_mut();
        query.append_pair("app", client);
        for service in services {
            if service.is_empty() {
                return None;
            }
            query.append_pair("service", service);
        }
    }
    super::fetch::consent_link(url.as_str()).then(|| url.to_string())
}

impl AuthState {
    /// A service check only supplies refusal guidance. Resource admission still checks all authority.
    // formal: core — Only the exact owner's current handle can require additional consent. | person_access::renewal
    pub async fn review_handle_services(
        &self,
        owner: &SubjectId,
        issuer: &KeyIssuer,
        required: &[ServiceId],
        operation: Operation,
    ) -> Option<Response> {
        use super::problem;
        let AuthMode::Provider { client_id, .. } = &self.mode else {
            return None;
        };
        let mut row = match self.store.subject(owner).await {
            Ok(Some(row)) if row.subject == *owner && row.validate().is_ok() => row,
            _ => return Some(middleware::identity_failure()),
        };
        if row.renewal() != Renewal::Handle || required.is_empty() {
            return None;
        }
        let Some(token) = row.usable_tokens(SystemTime::now()) else {
            return Some(middleware::identity_failure());
        };
        let connections = match issuer
            .consent_connections(token.access_token.expose(), required)
            .await
        {
            Ok(ids) => ids,
            // Existing admission owns unavailable or inactive connections.
            Err(KeyIssuerError::ServiceNotGranted(_) | KeyIssuerError::EmptyGrant) => return None,
            Err(_) => return Some(middleware::identity_failure()),
        };
        if missing(&row, &connections).is_some_and(|ids| ids.is_empty()) {
            return None;
        }
        // Consent may have widened since the short token was issued. Recheck
        // through the normal lease before asking for the same services again.
        let incarnation = row.incarnation.clone();
        if refresh::refresh(self, &mut row, true).await.is_err()
            || row.incarnation != incarnation
            || row.renewal() != Renewal::Handle
        {
            return Some(middleware::identity_failure());
        }
        let Some(ids) = missing(&row, &connections) else {
            return Some(middleware::identity_failure());
        };
        if ids.is_empty() {
            return None;
        }
        Some(match link(&self.nyxid_public_url, client_id, &ids) {
            Some(url) => problem::consent(operation, AfterFetch::AskConsent, Some(url)),
            None => middleware::identity_failure(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_carries_only_the_app_and_distinct_missing_connections() {
        let ids = BTreeSet::from(["a+b".into(), "b&more".into()]);
        assert_eq!(link("https://issuer.example.test/prefix?old=1#fragment","client id",&ids).unwrap(),
            "https://issuer.example.test/oauth-consent?app=client+id&service=a%2Bb&service=b%26more");
        for origin in [
            "http://issuer.example.test",
            "https://name@issuer.example.test",
            "",
        ] {
            assert!(link(origin, "client", &ids).is_none());
        }
        assert!(link("https://issuer.example.test", "client", &BTreeSet::new()).is_none());
        assert!(link(
            "https://issuer.example.test",
            "client",
            &BTreeSet::from(["x".repeat(2049)])
        )
        .is_none());
    }
}
