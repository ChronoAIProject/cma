//! Pre-admission guidance for an existing, restricted provider access.
use axum::response::Response;
use layer2_core::{ServiceId, SubjectId};
use std::{collections::BTreeSet, time::SystemTime};

use crate::{
    access_consent::{missing_names, review_services, ReviewAction, ReviewPoint, ServiceRead},
    auth::{
        keys::{KeyIssuer, KeyIssuerError},
        middleware, oauth_commands, refresh, AuthMode, AuthState,
    },
    consent_guidance::{
        consent_destination, consent_parameter, Destination, LinkAction, LinkRequest, Names,
        QueryField,
    },
    person_access::Renewal,
    SubjectAuthState,
};

struct ServiceClaims {
    all: Option<bool>,
    allowed: Option<Vec<String>>,
}

// formal: blocked — Read the clock and decode service claims only for an unexpired, nonblank token. | SystemTime and JSON decoding | SubjectAuthState::usable_tokens gates decoding. review_reuses_one_listing_across_one_renewal checks that access_consent::missing_names sees the renewed claims. | access_consent::io::consent_reads_follow_owner_and_provider_decisions
fn live_claims(row: &SubjectAuthState, now: impl FnOnce() -> SystemTime) -> Option<ServiceClaims> {
    let token = row.usable_tokens(now())?;
    let claims = oauth_commands::claims(token.access_token.expose());
    let all = claims
        .as_ref()
        .and_then(|c| c["allow_all_services"].as_bool());
    let allowed: Option<Vec<String>> = claims
        .as_ref()
        .and_then(|c| c.get("allowed_service_ids"))
        .and_then(|ids| serde_json::from_value(ids.clone()).ok());
    Some(ServiceClaims { all, allowed })
}

// formal: core — Collect the complete set of missing names in lexical order. | access_consent::missing_names
fn missing(
    claims: Option<&ServiceClaims>,
    required: &[(String, Option<String>)],
) -> Option<BTreeSet<String>> {
    missing_names(
        claims.is_some(),
        claims.and_then(|c| c.all),
        claims.and_then(|c| c.allowed.as_deref()),
        required,
    )
    .map(|names| names.into_iter().cloned().collect())
}

// formal: blocked — Check provider text before parsing and return no URL on a parse error. | reqwest::Url | consent_guidance::consent_destination checks length, controls and whitespace before URL parsing. | access_consent::io::consent_reads_follow_owner_and_provider_decisions
pub(super) fn parse_destination(raw: &str) -> Option<reqwest::Url> {
    let length = LinkRequest::Length {
        bytes: raw.len(),
        stored_names: None,
    };
    if consent_destination(None, length) != LinkAction::CheckText {
        return None;
    }
    let text = LinkRequest::Text {
        stored: false,
        control: raw.chars().any(char::is_control),
        whitespace: raw.chars().any(char::is_whitespace),
    };
    if consent_destination(None, text) != LinkAction::Parse {
        return None;
    }
    reqwest::Url::parse(raw).ok()
}

// formal: core — Check the parsed URL under the requested link policy. | consent_guidance::consent_destination
pub(super) fn destination(url: &reqwest::Url, request: LinkRequest<'_>) -> LinkAction {
    let facts = Destination {
        https: url.scheme() == "https",
        host: url.has_host(),
        username: !url.username().is_empty(),
        password: url.password().is_some(),
    };
    consent_destination(Some(facts), request)
}

// formal: blocked — Replace only service pairs and check the encoded URL again. | reqwest::Url | consent_guidance::consent_destination checks the names and destination. consent_guidance::consent_parameter classifies each pair before rewriting. | access_consent::io::consent_reads_follow_owner_and_provider_decisions
pub(super) fn named_link(base: &str, services: &BTreeSet<String>) -> Option<String> {
    let mut url = parse_destination(base)?;
    let names = Names {
        count: services.len(),
        blank: services.iter().any(|slug| slug.trim().is_empty()),
        control: services
            .iter()
            .any(|slug| slug.chars().any(char::is_control)),
    };
    if destination(&url, LinkRequest::Named { names }) != LinkAction::ReplaceServices {
        return None;
    }
    let pairs: Vec<_> = url
        .query_pairs()
        .filter(|(key, value)| consent_parameter(key, value) != QueryField::Service)
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    {
        let mut query = url.query_pairs_mut();
        query.clear().extend_pairs(pairs);
        for slug in services {
            query.append_pair("service", slug);
        }
    }
    super::fetch::consent_link(url.as_str()).then(|| url.to_string())
}

// formal: blocked — Join the consent path and encode the client before adding service names. | reqwest::Url | consent_guidance::consent_destination checks the origin and client. A failed parse or join yields no link. | access_consent::io::consent_reads_follow_owner_and_provider_decisions
fn link(base: &str, client: &str, services: &BTreeSet<String>) -> Option<String> {
    let url = parse_destination(base)?;
    let request = LinkRequest::Application {
        client: !client.is_empty(),
    };
    if destination(&url, request) != LinkAction::Build {
        return None;
    }
    let mut url = url.join("/oauth-consent").ok()?;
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

    // formal: blocked — Check the selected token before listing connections and return the first failure without renewal. | async, HTTP | Decided by access_consent::review_services and access_consent::missing_names. | access_consent::io::consent_reads_follow_owner_and_provider_decisions
    pub async fn missing_key_services(
        &self,
        owner: &SubjectId,
        issuer: &KeyIssuer,
        token: &crate::SecretValue,
        required: &[ServiceId],
    ) -> Result<Option<(Vec<String>, Option<String>)>, KeyIssuerError> {
        Ok(self
            .service_review(owner, issuer, Some(token), required, SystemTime::now)
            .await?
            .map(|(names, link)| (names.into_iter().collect(), link)))
    }

    /// A service check only supplies refusal guidance. Resource admission still checks all authority.
    // formal: blocked — Read the owner before listing services and return any refusal after at most one renewal. | async, HTTP | Decided by access_consent::review_services and access_consent::missing_names. | access_consent::io::consent_reads_follow_owner_and_provider_decisions
    pub async fn review_handle_services(
        &self,
        owner: &SubjectId,
        issuer: &KeyIssuer,
        required: &[ServiceId],
    ) -> Option<Response> {
        match self
            .service_review(owner, issuer, None, required, SystemTime::now)
            .await
        {
            Ok(None) => None,
            Ok(Some((names, url))) => Some(super::problem::services(&names, url)),
            Err(_) => Some(middleware::identity_failure()),
        }
    }

    // formal: blocked — Forward the observed row and token only at their requested steps and reuse the listing after renewal. | async, HTTP | SubjectAuthState::validate supplies validity through person_access::complete_row and fencing::SubjectFencing::validate. access_consent::review_services compares owner and subject before the clock. access_consent::missing_names checks the grant. | access_consent::io::consent_reads_follow_owner_and_provider_decisions
    pub(super) async fn service_review(
        &self,
        owner: &SubjectId,
        issuer: &KeyIssuer,
        selected: Option<&crate::SecretValue>,
        required: &[ServiceId],
        now: impl Fn() -> SystemTime,
    ) -> Result<Option<(BTreeSet<String>, Option<String>)>, KeyIssuerError> {
        use ReviewAction::*;
        let app = match &self.mode {
            AuthMode::Provider { client_id, .. } => Some(client_id),
            _ => None,
        };
        let unavailable = || KeyIssuerError::Unavailable("owner access changed".into());
        let step = review_services(ReviewPoint::Start {
            offered: self.key_access_offered(),
            provider: app.is_some(),
        });
        let client = match (step, app) {
            (Skip, _) => return Ok(None),
            (ReadOwner, Some(client)) => client,
            _ => return Err(unavailable()),
        };

        let row = self.store.subject(owner).await.ok().flatten();
        let step = review_services(ReviewPoint::Owner {
            owner: owner.as_str(),
            subject: row.as_ref().map(|r| r.subject.as_str()),
            valid: row.as_ref().is_some_and(|r| r.validate().is_ok()),
        });
        let mut row = match (step, row) {
            (CheckCredential, Some(row)) => row,
            _ => return Err(unavailable()),
        };
        let key = selected.is_some();
        let handle = row.renewal() == Renewal::Handle;
        let empty = required.is_empty();
        match review_services(ReviewPoint::Requirements { key, handle, empty }) {
            Skip => return Ok(None),
            ReadToken => {}
            _ => return Err(unavailable()),
        }
        let live = row.usable_tokens(now());
        let step = review_services(ReviewPoint::Credential {
            handle,
            empty,
            live: live.is_some(),
            selected: selected.map(|token| live.is_some_and(|t| t.access_token == *token)),
        });
        let token = match (step, live) {
            (Skip, _) => return Ok(None),
            (ReadConnections, Some(tokens)) => &tokens.access_token,
            _ => return Err(unavailable()),
        };

        let read = issuer.consent_connections(token.expose(), required).await;
        let step = review_services(ReviewPoint::Connections {
            key,
            read: match &read {
                Ok(_) => ServiceRead::Granted,
                Err(KeyIssuerError::EmptyGrant) => ServiceRead::Empty,
                Err(KeyIssuerError::ServiceNotGranted(_)) => ServiceRead::Unlisted,
                Err(_) => ServiceRead::Failure,
            },
        });
        let connections = match (step, read) {
            (Skip, Err(_)) => return Ok(None),
            (Propagate, Err(error)) => return Err(error),
            (Compare, Ok(connections)) => connections,
            _ => return Err(unavailable()),
        };

        let mut renewed = false;
        loop {
            let names = missing(live_claims(&row, &now).as_ref(), &connections);
            let step = review_services(ReviewPoint::Scope {
                key,
                renewed,
                missing: names.as_ref().map(|set| !set.is_empty()),
            });
            match (step, names) {
                (Skip, Some(_)) => return Ok(None),
                (Name, Some(names)) => {
                    let url = link(&self.nyxid_public_url, client, &names);
                    return Ok(Some((names, url)));
                }
                (Renew, _) => {}
                _ => return Err(unavailable()),
            }
            let incarnation = row.incarnation.clone();
            let result = refresh::refresh(self, &mut row, true).await;
            let step = review_services(ReviewPoint::Renewed {
                offered: self.key_access_offered(),
                success: result.is_ok(),
                same: row.incarnation == incarnation,
                handle: row.renewal() == Renewal::Handle,
            });
            match (step, result) {
                (Skip, _) => return Ok(None),
                (Compare, Ok(())) => renewed = true,
                _ => return Err(unavailable()),
            }
        }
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
