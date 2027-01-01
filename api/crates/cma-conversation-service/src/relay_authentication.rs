use crate::relay_auth_rules::{
    relay_admit_nonce, relay_ignore_default_accept, relay_keep_nonce, relay_nonce_plan,
    relay_nonce_prefix, relay_proof_expiry, relay_proof_fresh, relay_request_id,
    relay_unique_receipt, NonceAdmission, RelayNoncePlan, RelayRequestId,
};
use crate::{file_identity, file_read, file_write, ingress};
use layer2_core::agent_ownership::OwnershipToken;
use std::marker::PhantomData;

const PROOF: &str = ingress::RELAY_PROOF_HEADER;

pub trait RelayAuthenticationHost {
    fn request_id(headers: &HeaderMap) -> Option<&str>;
    fn settings_patch(path: &str, method: &Method) -> bool;
}

/// Enables verbatim header signing for the existing integration fixtures.
#[doc(hidden)]
pub trait RelayAuthenticationFixtures: RelayAuthenticationHost {}

use axum::http::{HeaderMap, HeaderValue, Method, Uri};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use ring::hmac;
use std::{
    collections::BTreeMap,
    sync::Mutex,
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Proof {
    pub sender: String,
    pub owner: OwnershipToken,
    nonce: String,
    until: u64,
}

pub const REQUEST_ID: &str = "x-request-id";
// Peers already accept opaque, signed nonces. A prefix negotiates the reply
// without adding a proof field or trusting a header from the public request.
const FILE_HANDOFF_NONCE: &str = "file-handoff:";
// Older receivers recognize this as a file handoff and verify the caller
// independently. Older senders never issue the versioned nonce.
const FILE_PREVIEW_IDENTITY_NONCE: &str = "file-handoff:preview-identity-v1:";
const FILE_WRITE_HANDOFF_NONCE: &str = "file-write-handoff:";
const SETTINGS_HANDOFF_NONCE: &str = "settings-handoff:";
const WRITE_NOT_ENTERED: &[u8] = b"cma-file-write-not-entered-v1\0";

pub struct WriteNotEntered {
    key: hmac::Key,
    message: Vec<u8>,
}

impl WriteNotEntered {
    // formal: core — Require exactly one receipt header before decoding and authenticating the original reply. | crate::relay_auth_rules::relay_unique_receipt
    pub fn verify(&self, headers: &HeaderMap) -> bool {
        let mut values = headers.get_all(file_write::NOT_ENTERED_HEADER).iter();
        let Some(tag) = values.next() else {
            return false;
        };
        if !relay_unique_receipt(1 + usize::from(values.next().is_some())) {
            return false;
        }
        URL_SAFE_NO_PAD
            .decode(tag.as_bytes())
            .is_ok_and(|tag| hmac::verify(&self.key, &self.message, &tag).is_ok())
    }
}

impl Proof {
    // formal: core — Use the original ten-second lifetime on the host clock observation. | crate::relay_auth_rules::relay_proof_expiry
    fn new(sender: &str, owner: &OwnershipToken, nonce: String) -> Result<Self, ()> {
        Ok(Self {
            sender: sender.into(),
            owner: owner.clone(),
            nonce,
            until: relay_proof_expiry(now()?).ok_or(())?,
        })
    }

    // formal: core — Require the exact original capability prefix. | crate::relay_auth_rules::relay_nonce_prefix
    pub fn issued_file_preview_identity(&self) -> bool {
        relay_nonce_prefix(
            self.nonce.as_bytes(),
            FILE_PREVIEW_IDENTITY_NONCE.as_bytes(),
        )
    }

    // formal: core — Apply the original freshness horizon to the single clock observation. | crate::relay_auth_rules::relay_proof_fresh
    pub fn is_current(&self) -> bool {
        relay_proof_fresh(now(), self.until)
    }

    // formal: core — Require the exact original capability prefix. | crate::relay_auth_rules::relay_nonce_prefix
    pub fn reports_file_handoff(&self) -> bool {
        relay_nonce_prefix(self.nonce.as_bytes(), FILE_HANDOFF_NONCE.as_bytes())
    }

    // formal: core — Require the exact original capability prefix. | crate::relay_auth_rules::relay_nonce_prefix
    pub fn reports_file_write_handoff(&self) -> bool {
        relay_nonce_prefix(self.nonce.as_bytes(), FILE_WRITE_HANDOFF_NONCE.as_bytes())
    }

    // formal: core — Require the exact original capability prefix. | crate::relay_auth_rules::relay_nonce_prefix
    pub fn reports_settings_handoff(&self) -> bool {
        relay_nonce_prefix(self.nonce.as_bytes(), SETTINGS_HANDOFF_NONCE.as_bytes())
    }
}

pub struct Authentication<Host> {
    key: hmac::Key,
    host: PhantomData<fn() -> Host>,
    nonces: Mutex<BTreeMap<String, u64>>,
    file_write_handoff: std::sync::OnceLock<()>,
}

impl<Host: RelayAuthenticationHost> Authentication<Host> {
    // formal: no decision — Retain the original key, an empty nonce table and an unset handoff capability.
    pub fn new(key: hmac::Key) -> Self {
        Self {
            key,
            host: PhantomData,
            nonces: Mutex::default(),
            file_write_handoff: Default::default(),
        }
    }

    // formal: no decision — Initialize separate nonce custody over the original key.
    pub fn isolated(&self) -> Self {
        Self::new(self.key.clone())
    }

    // formal: no decision — Record the original one-way local handoff capability.
    pub fn enable_file_write_handoff(&self) {
        self.file_write_handoff.get_or_init(|| ());
    }

    // formal: no decision — Project the flag as the presence of the recorded local capability.
    pub fn file_write_handoff_enabled(&self) -> bool {
        self.file_write_handoff.get().is_some()
    }

    // formal: no decision — Produce the same provider signature and standard Base64 header.
    pub fn write_not_entered_tag(&self, proof: &[u8]) -> HeaderValue {
        let mut context = hmac::Context::with_key(&self.key);
        context.update(WRITE_NOT_ENTERED);
        context.update(proof);
        let encoded = URL_SAFE_NO_PAD.encode(context.sign().as_ref());
        HeaderValue::from_str(&encoded).expect("base64 header")
    }

    // formal: no decision — Keep the same key and exact reply message bytes.
    pub fn write_not_entered_verifier(&self, proof: &[u8]) -> WriteNotEntered {
        WriteNotEntered {
            key: self.key.clone(),
            message: [WRITE_NOT_ENTERED, proof].concat(),
        }
    }

    /// The exact headers an internal request sends: `headers`, the request ID
    /// the receiver will see, and a proof over both.
    ///
    /// `x-request-id` is signed, and the receiving replica's request context
    /// normalizes it or assigns a fresh one before the relay verifies the
    /// proof. A sender that signed without it was refused as forged, so every
    /// sender fixes the receiver's view of it here, signs exactly that map and
    /// must send exactly the returned map.
    // formal: core — Keep the selected nonce and canonical request ID for the original signed header map. | crate::relay_auth_rules::relay_nonce_plan
    pub fn signed_headers(
        &self,
        sender: &str,
        owner: &OwnershipToken,
        method: &Method,
        uri: &Uri,
        headers: HeaderMap,
        body: &[u8],
    ) -> Result<HeaderMap, ()> {
        let proof = Proof::new(sender, owner, self.nonce(method, uri, body))?;
        self.attach_proof(proof, method, uri, headers, body)
    }

    // formal: no decision — Sign the same preview marker and original projected header.
    pub fn signed_file_preview_headers(
        &self,
        sender: &str,
        owner: &OwnershipToken,
        uri: &Uri,
        mut headers: HeaderMap,
        projection: impl Into<HeaderValue>,
    ) -> Result<HeaderMap, ()> {
        let nonce = format!("{FILE_PREVIEW_IDENTITY_NONCE}{}", uuid::Uuid::new_v4());
        let proof = Proof::new(sender, owner, nonce)?;
        headers.insert(file_identity::HEADER, projection.into());
        self.attach_proof(proof, &Method::GET, uri, headers, &[])
    }

    // formal: core — Commit the host's exact request ID or a new UUID before native signing. | crate::relay_auth_rules::relay_request_id
    fn attach_proof(
        &self,
        proof: Proof,
        method: &Method,
        uri: &Uri,
        mut headers: HeaderMap,
        body: &[u8],
    ) -> Result<HeaderMap, ()> {
        let id = match relay_request_id(Host::request_id(&headers)) {
            RelayRequestId::Keep(id) => id.to_owned(),
            RelayRequestId::Generate => uuid::Uuid::new_v4().to_string(),
        };
        headers.remove(REQUEST_ID);
        headers.insert(REQUEST_ID, HeaderValue::from_str(&id).map_err(|_| ())?);
        headers.remove(PROOF);
        let proof = self.encode_proof(proof, method, uri, &headers, body)?;
        headers.insert(PROOF, HeaderValue::from_str(&proof).map_err(|_| ())?);
        Ok(headers)
    }

    /// Sign the supplied header map verbatim. The CMA protocol fixtures use this
    /// path to check receipt rejection with the original unnormalized headers.
    #[doc(hidden)]
    // formal: no decision — Sign the exact supplied fixture headers using the existing provider.
    pub fn sign(
        &self,
        sender: &str,
        owner: &OwnershipToken,
        method: &Method,
        uri: &Uri,
        headers: &HeaderMap,
        body: &[u8],
    ) -> Result<String, ()>
    where
        Host: RelayAuthenticationFixtures,
    {
        let proof = Proof::new(sender, owner, self.nonce(method, uri, body))?;
        self.encode_proof(proof, method, uri, headers, body)
    }

    // formal: core — Keep the original file, settings and conditional-write precedence and lazy reads. | crate::relay_auth_rules::relay_nonce_plan
    fn nonce(&self, method: &Method, uri: &Uri, body: &[u8]) -> String {
        let nonce = uuid::Uuid::new_v4();
        let file_read = file_read::eligible(uri.path(), method);
        let plan = match relay_nonce_plan(file_read, None, false, None) {
            RelayNoncePlan::CheckSettings => {
                let settings = Host::settings_patch(uri.path(), method);
                let enabled = !settings && self.file_write_handoff_enabled();
                match relay_nonce_plan(false, Some(settings), enabled, None) {
                    RelayNoncePlan::CheckWrite => relay_nonce_plan(
                        false,
                        Some(false),
                        true,
                        Some(file_write::eligible(uri.path(), method, body)),
                    ),
                    plan => plan,
                }
            }
            plan => plan,
        };
        match plan {
            RelayNoncePlan::FileRead => format!("{FILE_HANDOFF_NONCE}{nonce}"),
            RelayNoncePlan::Settings => format!("{SETTINGS_HANDOFF_NONCE}{nonce}"),
            RelayNoncePlan::FileWrite => format!("{FILE_WRITE_HANDOFF_NONCE}{nonce}"),
            RelayNoncePlan::Ordinary => nonce.to_string(),
            RelayNoncePlan::CheckSettings | RelayNoncePlan::CheckWrite => {
                unreachable!("the reached route has already supplied its observation")
            }
        }
    }

    // formal: no decision — Encode the exact supplied proof and return its provider signature.
    fn encode_proof(
        &self,
        proof: Proof,
        method: &Method,
        uri: &Uri,
        headers: &HeaderMap,
        body: &[u8],
    ) -> Result<String, ()> {
        let encoded = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&proof).map_err(|_| ())?);
        let signature = hmac::sign(&self.key, &message(&encoded, method, uri, headers, body)?);
        Ok(format!(
            "{encoded}.{}",
            URL_SAFE_NO_PAD.encode(signature.as_ref())
        ))
    }

    // formal: core — Classify the exact authenticated nonce after pruning and before insertion. | crate::relay_auth_rules::relay_admit_nonce
    pub fn verify(
        &self,
        raw: &str,
        method: &Method,
        uri: &Uri,
        headers: &HeaderMap,
        body: &[u8],
    ) -> Result<Proof, ()> {
        let proof = self.verify_signature(raw, method, uri, headers, body)?;
        let now = now()?;
        let mut nonces = self.nonces.lock().unwrap();
        nonces.retain(|_, until| relay_keep_nonce(now, *until));
        let count = nonces.len();
        if relay_admit_nonce(count, None) != NonceAdmission::CheckRetained {
            return Err(());
        }
        let seen = nonces.contains_key(&proof.nonce);
        if relay_admit_nonce(count, Some(seen)) != NonceAdmission::Accept {
            return Err(());
        }
        nonces.insert(proof.nonce.clone(), proof.until);
        Ok(proof)
    }

    /// Classify a signed hop without consuming its nonce or granting authority.
    // formal: core — Cap the original proof and verify its freshness after native authentication. | crate::relay_auth_rules::relay_proof_fresh
    pub fn verify_signature(
        &self,
        raw: &str,
        method: &Method,
        uri: &Uri,
        headers: &HeaderMap,
        body: &[u8],
    ) -> Result<Proof, ()> {
        if !ingress::eligible_proof(1, raw.len()) {
            return Err(());
        }
        let (encoded, signature) = raw.split_once('.').ok_or(())?;
        let signature = URL_SAFE_NO_PAD.decode(signature).map_err(|_| ())?;
        hmac::verify(
            &self.key,
            &message(encoded, method, uri, headers, body)?,
            &signature,
        )
        .map_err(|_| ())?;
        let proof: Proof =
            serde_json::from_slice(&URL_SAFE_NO_PAD.decode(encoded).map_err(|_| ())?)
                .map_err(|_| ())?;
        if !proof.is_current() {
            return Err(());
        }
        Ok(proof)
    }
}

// formal: no decision — Return the host clock's Unix seconds or its original failure.
fn now() -> Result<u64, ()> {
    Ok(SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| ())?
        .as_secs())
}

// These are precisely the forwarded headers. Transport-generated framing and Host
// are excluded; caller credentials, resource proofs and replay IDs are signed.
pub use crate::ingress::forwarded_header as forwarded;

// formal: core — Keep the checked forwarded headers and omit only the one exact default Accept value. | crate::relay_auth_rules::relay_ignore_default_accept
fn message(
    encoded: &str,
    method: &Method,
    uri: &Uri,
    headers: &HeaderMap,
    body: &[u8],
) -> Result<Vec<u8>, ()> {
    let mut signed = BTreeMap::<String, Vec<String>>::new();
    for name in headers.keys().filter(|name| forwarded(name.as_str())) {
        // Reqwest supplies this semantically empty default when Accept is absent.
        if name == axum::http::header::ACCEPT {
            let count = headers.get_all(name).iter().count();
            let only = if count == 1 {
                headers.get(name).map(HeaderValue::as_bytes)
            } else {
                None
            };
            if relay_ignore_default_accept(name.as_str(), count, only) {
                continue;
            }
        }
        let values = headers
            .get_all(name)
            .iter()
            .map(|value| URL_SAFE_NO_PAD.encode(value.as_bytes()))
            .collect();
        signed.insert(name.to_string(), values);
    }
    serde_json::to_vec(&(
        encoded,
        method.as_str(),
        uri.path_and_query().map(|value| value.as_str()),
        signed,
        URL_SAFE_NO_PAD.encode(ring::digest::digest(&ring::digest::SHA256, body).as_ref()),
    ))
    .map_err(|_| ())
}

#[cfg(test)]
#[path = "relay_authentication_tests.rs"]
mod tests;
