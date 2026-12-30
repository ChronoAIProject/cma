//! Verification of the operator's same-response serving-process attestation.
use super::{digest, Error, Result};
use crate::alv2::{config::ReplicaIdentity, types::*};
use crate::decisions::{serving_identity_matches, ServingIdentity};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use reqwest::header::HeaderMap;
use ring::signature::{UnparsedPublicKey, ED25519};
use serde::{Deserialize, Serialize};

pub(super) const NONCE_HEADER: &str = "x-cma-qualification-nonce";
pub(super) const OBSERVATION_HEADER: &str = "x-cma-qualification-observation";
pub(super) const SIGNATURE_HEADER: &str = "x-cma-qualification-signature";

/// Issued by the independently authorized observer of the concrete upstream
/// process for this request. It binds the full response and a fresh nonce.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServingObservation {
    pub run_id: Id,
    pub lane: Lane,
    pub candidate_commit: Commit,
    pub origin_sha256: Sha,
    pub replica_ref: Id,
    pub process_ref: Id,
    pub nonce: Id,
    pub method: String,
    pub path: String,
    pub http_status: u16,
    pub response_sha256: Sha,
}

/// Keep the signed bytes for offline re-verification by the evidence consumer.
#[derive(Clone, Debug, PartialEq)]
pub struct VerifiedServingObservation {
    pub observation: ServingObservation,
    pub signed_bytes: Vec<u8>,
    pub signature: Vec<u8>,
}

impl std::ops::Deref for VerifiedServingObservation {
    type Target = ServingObservation;

    fn deref(&self) -> &Self::Target {
        &self.observation
    }
}

fn header<'a>(headers: &'a HeaderMap, key: &str) -> Result<&'a str> {
    let mut values = headers.get_all(key).iter();
    let first = values
        .next()
        .and_then(|value| value.to_str().ok())
        .ok_or(Error::Invalid("serving observation unavailable"))?;
    if values.next().is_some() || first.len() > 8192 {
        return Err(Error::Invalid("serving observation header"));
    }
    Ok(first)
}

fn public_key(value: &Sha) -> [u8; 32] {
    let mut bytes = [0; 32];
    for (index, byte) in bytes.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&value.as_str()[index * 2..index * 2 + 2], 16)
            .expect("validated Sha");
    }
    bytes
}

pub(super) fn verify(
    identity: &ReplicaIdentity,
    nonce: &Id,
    method: &str,
    path: &str,
    status: u16,
    body: &[u8],
    headers: &HeaderMap,
) -> Result<VerifiedServingObservation> {
    let encoded = header(headers, OBSERVATION_HEADER)?;
    let observation = URL_SAFE_NO_PAD
        .decode(encoded)
        .map_err(|_| Error::Invalid("serving observation encoding"))?;
    let signature = URL_SAFE_NO_PAD
        .decode(header(headers, SIGNATURE_HEADER)?)
        .map_err(|_| Error::Invalid("serving signature encoding"))?;
    UnparsedPublicKey::new(&ED25519, public_key(&identity.observation_public_key))
        .verify(&observation, &signature)
        .map_err(|_| Error::Invalid("serving observation signature"))?;
    let observed: ServingObservation = super::decode(&observation)?;
    if !serving_identity_matches(ServingIdentity {
        run: observed.run_id == identity.run_id,
        lane: observed.lane == identity.lane,
        candidate: observed.candidate_commit == identity.candidate_commit,
        origin: observed.origin_sha256 == identity.origin_sha256,
        replica: observed.replica_ref == identity.replica_ref,
        process: observed.process_ref == identity.process_ref,
        nonce: &observed.nonce == nonce,
        method: observed.method == method,
        path: observed.path == path,
        status: observed.http_status == status,
        body: observed.response_sha256 == digest(body),
    }) {
        return Err(Error::Invalid("serving observation identity"));
    }
    Ok(VerifiedServingObservation {
        observation: observed,
        signed_bytes: observation,
        signature,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::alv2::evidence::tests::id;
    use ring::signature::{Ed25519KeyPair, KeyPair};

    #[test]
    fn same_build_wrong_incarnation_is_rejected_even_with_valid_signature() {
        let key = Ed25519KeyPair::from_seed_unchecked(&[7; 32]).unwrap();
        let public = key
            .public_key()
            .as_ref()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        let identity = ReplicaIdentity {
            locator: id("binding"),
            operator_ref: id("operator"),
            origin_sha256: digest(b"https://example.invalid/"),
            observation_public_key: Sha::new(public).unwrap(),
            run_id: id("run"),
            candidate_commit: Commit::new("a".repeat(40)).unwrap(),
            lane: Lane::LocalCmaV2,
            replica_ref: id("replica"),
            process_ref: id("process-original"),
            image_digest: digest(b"image"),
            ready: true,
        };
        let nonce = id("nonce");
        let mut observed = ServingObservation {
            run_id: identity.run_id.clone(),
            lane: identity.lane,
            candidate_commit: identity.candidate_commit.clone(),
            origin_sha256: identity.origin_sha256.clone(),
            replica_ref: identity.replica_ref.clone(),
            process_ref: identity.process_ref.clone(),
            nonce: nonce.clone(),
            method: "GET".into(),
            path: "/readyz".into(),
            http_status: 200,
            response_sha256: digest(b"ready"),
        };
        let headers = |observed: &ServingObservation| {
            let bytes = serde_json::to_vec(observed).unwrap();
            let mut headers = HeaderMap::new();
            headers.insert(
                OBSERVATION_HEADER,
                URL_SAFE_NO_PAD.encode(&bytes).parse().unwrap(),
            );
            headers.insert(
                SIGNATURE_HEADER,
                URL_SAFE_NO_PAD
                    .encode(key.sign(&bytes).as_ref())
                    .parse()
                    .unwrap(),
            );
            headers
        };
        assert!(verify(
            &identity,
            &nonce,
            "GET",
            "/readyz",
            200,
            b"ready",
            &headers(&observed)
        )
        .is_ok());
        observed.process_ref = id("process-replaced");
        assert!(verify(
            &identity,
            &nonce,
            "GET",
            "/readyz",
            200,
            b"ready",
            &headers(&observed)
        )
        .is_err());
        observed.process_ref = identity.process_ref.clone();
        assert!(verify(
            &identity,
            &nonce,
            "GET",
            "/readyz",
            200,
            b"different",
            &headers(&observed)
        )
        .is_err());
        assert!(verify(
            &identity,
            &id("another-nonce"),
            "GET",
            "/readyz",
            200,
            b"ready",
            &headers(&observed)
        )
        .is_err());
    }
}
