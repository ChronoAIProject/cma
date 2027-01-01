//! Per-binding P-256 key material and single-request DPoP signatures.
use std::time::SystemTime;

use base64::{engine::general_purpose::URL_SAFE_NO_PAD as BASE64, Engine as _};
use layer2_core::StoreError;
use reqwest::{header::HeaderValue, Method, Url};
use ring::{
    rand::SystemRandom,
    signature::{EcdsaKeyPair, KeyPair, ECDSA_P256_SHA256_FIXED_SIGNING},
};
use serde_json::json;
use zeroize::Zeroizing;

use crate::SecretValue;

fn unavailable() -> StoreError {
    StoreError::Unavailable("provider proof unavailable".into())
}

pub(in crate::auth) fn generate_key() -> Result<SecretValue, StoreError> {
    let key = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &SystemRandom::new())
        .map_err(|_| unavailable())?;
    Ok(SecretValue::new(BASE64.encode(key.as_ref())))
}

/// Sign the issuer endpoint before any internal transport rewrite.
pub(in crate::auth) fn sign(
    key: &SecretValue,
    method: &Method,
    endpoint: &Url,
) -> Result<HeaderValue, StoreError> {
    let rng = SystemRandom::new();
    let der = Zeroizing::new(BASE64.decode(key.expose()).map_err(|_| unavailable())?);
    let pair = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &der, &rng)
        .map_err(|_| unavailable())?;
    // ring exports the uncompressed P-256 point as 0x04 followed by X and Y.
    let point = pair.public_key().as_ref();
    let header = json!({
        "typ": "dpop+jwt", "alg": "ES256",
        "jwk": {
            "kty": "EC", "crv": "P-256",
            "x": BASE64.encode(&point[1..33]), "y": BASE64.encode(&point[33..]),
        },
    });
    let mut htu = endpoint.clone();
    htu.set_query(None);
    htu.set_fragment(None);
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_err(|_| unavailable())?;
    let claims = json!({
        "htm": method.as_str(), "htu": htu.as_str(),
        "iat": now.as_secs(), "jti": crate::token::random_token(),
    });
    let input = format!(
        "{}.{}",
        BASE64.encode(header.to_string()),
        BASE64.encode(claims.to_string())
    );
    let signature = pair
        .sign(&rng, input.as_bytes())
        .map_err(|_| unavailable())?;
    let mut value =
        HeaderValue::from_str(&format!("{input}.{}", BASE64.encode(signature.as_ref())))
            .map_err(|_| unavailable())?;
    value.set_sensitive(true);
    Ok(value)
}

#[cfg(test)]
#[path = "proof_tests.rs"]
mod tests;
