//! Producer-scoped read of NyxID's standing for an exact payer.

use super::{
    bind_standing_response, valid_restricted_episode, StandingEvidence, StandingResponseIdentity,
};
use crate::completeness_contract::Number;
use reqwest::{Client, StatusCode, Url};
use serde::Deserialize;
use std::time::Duration;

const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_RESPONSE_BYTES: usize = 16 * 1024;

#[derive(Clone)]
pub struct NyxIdStandingClient {
    client: Client,
    endpoint: Url,
    issuer: String,
    issuer_origin: reqwest::Url,
    service: String,
}

pub struct NyxIdStandingAnswer {
    pub evidence: StandingEvidence,
    pub top_up_url: Option<Url>,
}

#[derive(Debug, thiserror::Error)]
pub enum NyxIdStandingError {
    #[error("NyxID standing unavailable")]
    Unavailable,
    #[error("NyxID standing credential was rejected")]
    Unauthorized,
    #[error("invalid NyxID standing response")]
    Invalid,
}

#[derive(Deserialize)]
struct StandingResponse {
    schema_version: u32,
    service_id: String,
    owner_ref: OwnerRef,
    funding_state: String,
    reason_code: String,
    standing_revision: Number,
    restricted_since_revision: Option<Number>,
    observed_at_ms: Number,
    valid_until_ms: Number,
    low: bool,
    top_up_url: Option<String>,
}

#[derive(Deserialize)]
struct OwnerRef {
    issuer: String,
    kind: String,
    subject: String,
}

impl NyxIdStandingClient {
    // formal: blocked — Reqwest constructs the no-redirect producer client.
    pub fn new(base: &Url, issuer: String, service: String) -> Result<Self, NyxIdStandingError> {
        let issuer_origin = Url::parse(&issuer).map_err(|_| NyxIdStandingError::Invalid)?;
        let client = cma_kit_http::outgoing::no_redirect_client()
            .timeout(REQUEST_TIMEOUT)
            .connect_timeout(Duration::from_secs(2))
            .retry(reqwest::retry::never())
            .build()
            .map_err(|_| NyxIdStandingError::Unavailable)?;
        Ok(Self {
            client,
            endpoint: base.clone(),
            issuer,
            issuer_origin,
            service,
        })
    }

    // formal: blocked — Reqwest and Serde read a bounded response and pass its plain identity and tags to bind_standing_response.
    pub async fn read(
        &self,
        bearer: &str,
        payer: &str,
    ) -> Result<NyxIdStandingAnswer, NyxIdStandingError> {
        let mut url = self.endpoint.clone();
        url.path_segments_mut()
            .map_err(|_| NyxIdStandingError::Invalid)?
            .pop_if_empty()
            .push("standing")
            .push(payer);
        let response = self
            .client
            .get(url)
            .bearer_auth(bearer)
            .send()
            .await
            .map_err(|_| NyxIdStandingError::Unavailable)?;
        match response.status() {
            StatusCode::OK => {}
            StatusCode::UNAUTHORIZED => return Err(NyxIdStandingError::Unauthorized),
            _ => return Err(NyxIdStandingError::Unavailable),
        }
        let body = cma_kit_http::outgoing::bounded_body(response, MAX_RESPONSE_BYTES, true)
            .await
            .map_err(|_| NyxIdStandingError::Invalid)?;
        let row: StandingResponse =
            serde_json::from_slice(&body).map_err(|_| NyxIdStandingError::Invalid)?;
        self.bind_answer(row, payer)
    }

    // formal: blocked — Reqwest Url resolves the optional link. The decision about the response is bind_standing_response.
    fn bind_answer(
        &self,
        row: StandingResponse,
        payer: &str,
    ) -> Result<NyxIdStandingAnswer, NyxIdStandingError> {
        let state = bind_standing_response(
            StandingResponseIdentity {
                service: &self.service,
                issuer: &self.issuer,
                payer,
            },
            StandingResponseIdentity {
                service: &row.service_id,
                issuer: &row.owner_ref.issuer,
                payer: &row.owner_ref.subject,
            },
            row.schema_version,
            &row.owner_ref.kind,
            &row.funding_state,
            &row.reason_code,
            row.low,
        )
        .ok_or(NyxIdStandingError::Invalid)?;
        let evidence = StandingEvidence {
            revision: row.standing_revision.0,
            restricted_since_revision: row.restricted_since_revision.map(|entry| entry.0),
            observed_at_ms: row.observed_at_ms.0,
            valid_until_ms: row.valid_until_ms.0,
            state,
            low: row.low,
        };
        if !valid_restricted_episode(evidence) {
            return Err(NyxIdStandingError::Invalid);
        }
        let top_up_url = row
            .top_up_url
            .and_then(|value| Url::parse(&value).ok())
            .filter(|url| {
                url.scheme() == "https"
                    && url.origin() == self.issuer_origin.origin()
                    && url.username().is_empty()
                    && url.password().is_none()
            });
        Ok(NyxIdStandingAnswer {
            evidence,
            top_up_url,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::credit_standing::CreditState;
    use serde_json::json;

    #[test]
    fn wire_standing_keeps_canonical_payer_evidence_and_filters_top_up_links() {
        let base = Url::parse("https://api.example/api/v1/billing/sandboxes/").unwrap();
        let client = NyxIdStandingClient::new(
            &base,
            "https://identity.example".into(),
            "fixture-service".into(),
        )
        .unwrap();
        let mut wire = json!({
            "schema_version": 1,
            "service_id": "fixture-service",
            "owner_ref": { "issuer": "https://identity.example", "kind": "user", "subject": "payer" },
            "funding_state": "restricted",
            "reason_code": "used_up",
            "standing_revision": "42",
            "restricted_since_revision": "39",
            "observed_at_ms": "1000",
            "valid_until_ms": "31000",
            "low": true,
            "top_up_url": "https://identity.example/billing/top-up",
        });

        let read = |wire| {
            let row = serde_json::from_value(wire).map_err(|_| NyxIdStandingError::Invalid)?;
            client.bind_answer(row, "payer")
        };
        let answer = read(wire.clone()).unwrap();
        assert_eq!(
            answer.evidence,
            StandingEvidence {
                revision: 42,
                restricted_since_revision: Some(39),
                observed_at_ms: 1_000,
                valid_until_ms: 31_000,
                state: CreditState::Restricted,
                low: true,
            }
        );
        assert_eq!(
            answer.top_up_url.unwrap().as_str(),
            "https://identity.example/billing/top-up"
        );

        wire["top_up_url"] = json!("https://other.example/top-up");
        assert!(read(wire.clone()).unwrap().top_up_url.is_none());
        wire["owner_ref"]["subject"] = json!("someone-else");
        assert!(matches!(
            read(wire.clone()),
            Err(NyxIdStandingError::Invalid)
        ));
        wire["owner_ref"]["subject"] = json!("payer");
        wire["standing_revision"] = json!("042");
        assert!(matches!(
            read(wire.clone()),
            Err(NyxIdStandingError::Invalid)
        ));
        wire["standing_revision"] = json!("9223372036854775808");
        assert!(matches!(
            read(wire.clone()),
            Err(NyxIdStandingError::Invalid)
        ));
        wire["standing_revision"] = json!("42");
        for invalid_episode in [
            json!(null),
            json!("039"),
            json!("0"),
            json!("43"),
            json!(39),
        ] {
            wire["restricted_since_revision"] = invalid_episode;
            assert!(matches!(
                read(wire.clone()),
                Err(NyxIdStandingError::Invalid)
            ));
        }
        wire["restricted_since_revision"] = json!("39");
        wire["funding_state"] = json!("normal");
        assert!(matches!(
            read(wire.clone()),
            Err(NyxIdStandingError::Invalid)
        ));
        wire["restricted_since_revision"] = json!(null);
        assert_eq!(
            read(wire.clone())
                .unwrap()
                .evidence
                .restricted_since_revision,
            None
        );
        wire.as_object_mut().unwrap().remove("low");
        assert!(matches!(read(wire), Err(NyxIdStandingError::Invalid)));
    }
}
