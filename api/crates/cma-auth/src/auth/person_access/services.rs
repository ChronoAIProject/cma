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
    person_access::{service_answer, Renewal, ServiceAnswer},
    SubjectAuthState,
};

// formal: no decision — Decode the issuer token’s explicit service list.
fn grant(row: &SubjectAuthState) -> Option<(bool, Vec<String>)> {
    let token = &row.usable_tokens(SystemTime::now())?.access_token;
    let claims = oauth_commands::claims(token.expose())?;
    let all = claims["allow_all_services"].as_bool()?;
    let allowed = serde_json::from_value(claims.get("allowed_service_ids")?.clone()).ok()?;
    Some((all, allowed))
}

// formal: core — Name only the services missing from an explicit grant. An unreadable grant can only retry. | person_access::service_answer
fn missing(
    row: &SubjectAuthState,
    required: &[(String, Option<String>)],
) -> Option<BTreeSet<String>> {
    let grant = grant(row);
    let mut missing = BTreeSet::new();
    for (id, slug) in required {
        let allowed = grant
            .as_ref()
            .map(|(all, ids)| renewal_scope_covers(*all, std::slice::from_ref(id), ids));
        match service_answer(true, allowed) {
            ServiceAnswer::Continue => {}
            ServiceAnswer::NameService => {
                missing.insert(slug.clone()?);
            }
            ServiceAnswer::Retry | ServiceAnswer::AskAccess => return None,
        }
    }
    Some(missing)
}

// formal: no decision — Replace only the service parameters on an accepted link with ordered, distinct slugs.
pub(super) fn named_link(base: &str, services: &BTreeSet<String>) -> Option<String> {
    if !super::fetch::consent_link(base) || services.is_empty() || services.len() > 40 {
        return None;
    }
    let mut url = reqwest::Url::parse(base).ok()?;
    let pairs: Vec<_> = url
        .query_pairs()
        .filter(|(key, _)| key != "service")
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    {
        let mut query = url.query_pairs_mut();
        query.clear().extend_pairs(pairs);
        for slug in services {
            if slug.trim().is_empty() || slug.chars().any(char::is_control) {
                return None;
            }
            query.append_pair("service", slug);
        }
    }
    super::fetch::consent_link(url.as_str()).then(|| url.to_string())
}

// formal: no decision — Construct the app link at the configured browser origin.
fn link(base: &str, client: &str, services: &BTreeSet<String>) -> Option<String> {
    if !super::fetch::consent_link(base) || client.is_empty() {
        return None;
    }
    let mut url = reqwest::Url::parse(base)
        .ok()?
        .join("/oauth-consent")
        .ok()?;
    url.query_pairs_mut().append_pair("app", client);
    named_link(url.as_str(), services)
}

impl AuthState {
    // formal: blocked — Reread the owner before forcing a renewal, then return only a live credential. | async, MongoDB | Decided by access_renewal::renewal_step, access_renewal::renewal_source, access_renewal::verification_step, person_access::complete_row and fencing::SubjectFencing::validate. | auth::person_access::tests::renewal_tests::a_new_generation_with_the_same_refused_credential_can_be_renewed_once
    pub async fn renew_refused_credential(
        &self,
        owner: &SubjectId,
        refused: &crate::SecretValue,
    ) -> Result<Option<crate::SecretValue>, layer2_core::StoreError> {
        use crate::access_renewal::{renewal_step, RenewalPoint, RenewalStep};
        let Some(mut row) = self.store.subject(owner).await? else {
            return Ok(None);
        };
        row.validate()?;
        match renewal_step(RenewalPoint::Refused {
            owner: row.subject == *owner,
            same: row
                .tokens
                .as_ref()
                .is_some_and(|tokens| tokens.access_token == *refused),
            renewable: row.renewal() != Renewal::Absent,
        }) {
            RenewalStep::WrongOwner => {
                return Err(layer2_core::StoreError::Malformed(
                    "credential owner mismatch".into(),
                ))
            }
            RenewalStep::Force => refresh::renew_current(self, &mut row, true).await?,
            RenewalStep::Adopt => {}
            _ => return Ok(None),
        }
        Ok(row
            .usable_tokens(SystemTime::now())
            .map(|tokens| tokens.access_token.clone()))
    }

    // formal: core — Compare the selected connections with this exact handle before issuing a replacement key. | person_access::service_answer
    pub async fn missing_key_services(
        &self,
        owner: &SubjectId,
        issuer: &KeyIssuer,
        token: &crate::SecretValue,
        required: &[ServiceId],
    ) -> Result<Option<(Vec<String>, Option<String>)>, KeyIssuerError> {
        if !self.key_access_offered() {
            return Ok(None);
        }
        let AuthMode::Provider { client_id, .. } = &self.mode else {
            return Ok(None);
        };
        let unavailable = || KeyIssuerError::Unavailable("owner access changed".into());
        let row = self
            .store
            .subject(owner)
            .await
            .map_err(|_| unavailable())?
            .ok_or_else(unavailable)?;
        if row.subject != *owner
            || row.validate().is_err()
            || row
                .usable_tokens(SystemTime::now())
                .is_none_or(|t| t.access_token != *token)
        {
            return Err(unavailable());
        }
        if row.renewal() != Renewal::Handle || required.is_empty() {
            return Ok(None);
        }
        let selected = issuer.consent_connections(token.expose(), required).await?;
        let slugs = missing(&row, &selected).ok_or_else(unavailable)?;
        if slugs.is_empty() {
            return Ok(None);
        }
        let url = link(&self.nyxid_public_url, client_id, &slugs);
        Ok(Some((slugs.into_iter().collect(), url)))
    }

    /// A service check only supplies refusal guidance. Resource admission still checks all authority.
    // formal: core — Only the exact owner's current handle can require additional consent. | person_access::renewal
    pub async fn review_handle_services(
        &self,
        owner: &SubjectId,
        issuer: &KeyIssuer,
        required: &[ServiceId],
    ) -> Option<Response> {
        use super::problem;
        if !self.key_access_offered() {
            return None;
        }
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
        let renewed = refresh::refresh(self, &mut row, true).await;
        if !self.key_access_offered() {
            return None;
        }
        if renewed.is_err() || row.incarnation != incarnation || row.renewal() != Renewal::Handle {
            return Some(middleware::identity_failure());
        }
        let Some(slugs) = missing(&row, &connections) else {
            return Some(middleware::identity_failure());
        };
        if slugs.is_empty() {
            return None;
        }
        let url = link(&self.nyxid_public_url, client_id, &slugs);
        Some(problem::services(&slugs, url))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_carries_only_the_app_and_distinct_missing_slugs() {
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
