use std::time::{Duration, SystemTime};

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use serde::Deserialize;
use zeroize::Zeroizing;

use cma_auth::SecretValue;

use super::SubscriptionError;

#[path = "subscription_tokens_ingress.rs"]
mod ingress;

#[cfg(test)]
const MAX_CACHE_BYTES: usize = crate::rules::NATIVE_CACHE_BYTES as usize;

pub(crate) type CacheDecodeError =
    crate::rules::SubscriptionCacheDecodeFailure<layer3_adapter::ingress_budget::AdmissionRefusal>;

/// Native Codex owns the OAuth protocol. Only its private, encrypted cache enters
/// this boundary; neither browser-submitted JWTs nor sandbox auth files do.
#[derive(Debug, Clone)]
pub struct SubscriptionTokens {
    pub access_token: SecretValue,
    pub account_id: String,
    pub plan_type: Option<String>,
    pub expires_at: SystemTime,
}

#[derive(Deserialize)]
struct NativeAuth {
    tokens: NativeTokens,
}

#[derive(Deserialize)]
struct NativeTokens {
    access_token: String,
    refresh_token: String,
    id_token: String,
    account_id: String,
}

impl Drop for NativeTokens {
    // formal: no decision — Zeroize the three original credential strings on drop.
    fn drop(&mut self) {
        use zeroize::Zeroize as _;
        self.access_token.zeroize();
        self.refresh_token.zeroize();
        self.id_token.zeroize();
    }
}

#[derive(Deserialize)]
struct Claims {
    exp: u64,
    #[serde(rename = "https://api.openai.com/auth")]
    auth: AccountClaims,
}

#[derive(Deserialize)]
struct AccountClaims {
    chatgpt_account_id: String,
    chatgpt_plan_type: Option<String>,
}

impl SubscriptionTokens {
    // formal: blocked — Serde and Base64 decode the checked cache and account payload. SystemTime constructs the checked epoch expiry. | admitted_cache_preserves_jwt_segment_and_base64_rules
    pub(crate) fn from_native_cache(cache: &SecretValue) -> Result<Self, SubscriptionError> {
        if !crate::rules::native_cache_length_fits(cache.expose().len()) {
            return Err(SubscriptionError::InvalidAccount);
        }
        let native: NativeAuth =
            serde_json::from_str(cache.expose()).map_err(|_| SubscriptionError::InvalidAccount)?;
        let token = &native.tokens;
        if !crate::rules::valid_native_cache_identity(
            !token.refresh_token.trim().is_empty(),
            !token.id_token.trim().is_empty(),
            token.account_id.len(),
            token.account_id.chars().any(char::is_control),
        ) {
            return Err(SubscriptionError::InvalidAccount);
        }
        let mut segments = token.access_token.split('.');
        let payload = crate::rules::native_cache_payload([
            segments.next(),
            segments.next(),
            segments.next(),
            segments.next(),
        ])
        .ok_or(SubscriptionError::InvalidAccount)?;
        let decoded = Zeroizing::new(
            URL_SAFE_NO_PAD
                .decode(payload)
                .map_err(|_| SubscriptionError::InvalidAccount)?,
        );
        let claims: Claims =
            serde_json::from_slice(&decoded).map_err(|_| SubscriptionError::InvalidAccount)?;
        if !crate::rules::account_matches(&claims.auth.chatgpt_account_id, &token.account_id) {
            return Err(SubscriptionError::InvalidAccount);
        }
        let expires_at = SystemTime::UNIX_EPOCH
            .checked_add(Duration::from_secs(claims.exp))
            .ok_or(SubscriptionError::InvalidAccount)?;
        Ok(Self {
            access_token: SecretValue::new(token.access_token.clone()),
            account_id: token.account_id.clone(),
            plan_type: claims.auth.chatgpt_plan_type,
            expires_at,
        })
    }

    // formal: core — Convert the remaining duration to nanoseconds and enforce the checked expiry margin. | rules::usable_token
    pub fn usable_at(&self, now: SystemTime) -> bool {
        crate::rules::usable_token(
            self.expires_at
                .duration_since(now)
                .ok()
                .map(|remaining| remaining.as_nanos()),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn cache(account: &str, claim_account: &str, exp: u64) -> SecretValue {
        let claims = serde_json::json!({
            "exp": exp,
            "https://api.openai.com/auth": {
                "chatgpt_account_id": claim_account, "chatgpt_plan_type": "plus"
            }
        });
        let access = format!(
            "fixture.{}.fixture",
            URL_SAFE_NO_PAD.encode(claims.to_string())
        );
        SecretValue::new(
            serde_json::json!({"tokens": {
                "access_token": access, "refresh_token": "fixture-refresh-secret",
                "id_token": "fixture-id-secret", "account_id": account
            }})
            .to_string(),
        )
    }

    #[test]
    fn expiry_margin_and_debug_redaction() {
        let tokens = SubscriptionTokens::from_native_cache(&cache("one", "one", 1000)).unwrap();
        assert!(tokens.usable_at(SystemTime::UNIX_EPOCH + Duration::from_secs(879)));
        assert!(!tokens.usable_at(SystemTime::UNIX_EPOCH + Duration::from_secs(880)));
        assert_eq!(tokens.account_id, "one");
        assert_eq!(tokens.plan_type.as_deref(), Some("plus"));
        assert!(!format!("{tokens:?}").contains(tokens.access_token.expose()));
    }

    #[test]
    fn rejects_cross_account_and_nonrenewable_caches() {
        assert_eq!(
            SubscriptionTokens::from_native_cache(&cache("one", "two", 1000)).unwrap_err(),
            SubscriptionError::InvalidAccount
        );
        let missing = SecretValue::new(
            cache("one", "one", 1000)
                .expose()
                .replace("fixture-refresh-secret", ""),
        );
        assert_eq!(
            SubscriptionTokens::from_native_cache(&missing).unwrap_err(),
            SubscriptionError::InvalidAccount
        );
        assert_eq!(
            SubscriptionTokens::from_native_cache(&SecretValue::new("{}".into())).unwrap_err(),
            SubscriptionError::InvalidAccount
        );
    }
}
