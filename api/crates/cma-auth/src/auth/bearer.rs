//! Strict extraction of one HTTP bearer credential.

use std::borrow::Cow;

use axum::http::{header, HeaderMap};
use base64::Engine as _;
use serde::de::{Deserialize, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};

const MAX_BEARER_LEN: usize = 64 * 1024;
const AMBIENT_MASK: u32 = (1 << 8) - 1;
const PERSONAL_MASK: u32 = (1 << 11) - 1;
const COMMAND_MASK: u32 = (1 << 20) - 1;

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum TokenType {
    #[default]
    Other,
    Access,
    RestrictedAmbient,
}

#[derive(Default)]
struct JwtClaims {
    token_type: TokenType,
    restricted: u32,
}

impl JwtClaims {
    fn permits_ambient(&self) -> bool {
        self.token_type != TokenType::RestrictedAmbient && (self.restricted & AMBIENT_MASK) == 0
    }

    fn permits_personal(&self) -> bool {
        self.token_type != TokenType::RestrictedAmbient && (self.restricted & PERSONAL_MASK) == 0
    }

    fn permits_independent_commands(&self) -> bool {
        self.token_type == TokenType::Access && (self.restricted & COMMAND_MASK) == 0
    }
}

fn claim_bit(key: &str) -> Option<(u32, bool)> {
    match key {
        "relay" => Some((0, true)),
        "nyx_request" => Some((1, false)),
        "relay_api_key_id" => Some((2, false)),
        "relay_api_key_name" => Some((3, false)),
        "relay_allowed_service_ids" => Some((4, false)),
        "relay_allowed_node_ids" => Some((5, false)),
        "relay_allow_all_services" => Some((6, false)),
        "relay_allow_all_nodes" => Some((7, false)),
        "sa" => Some((8, true)),
        "delegated" => Some((9, true)),
        "act" => Some((10, false)),
        "cnf" => Some((11, false)),
        "resources" => Some((12, false)),
        "resource" => Some((13, false)),
        "allowed_service_ids" => Some((14, false)),
        "allowed_node_ids" => Some((15, false)),
        "allow_all_services" => Some((16, false)),
        "allow_all_nodes" => Some((17, false)),
        "api_key_id" => Some((18, false)),
        "assistant_forward" => Some((19, false)),
        _ => None,
    }
}

struct BorrowedKey<'a>(Cow<'a, str>);

impl<'de> Deserialize<'de> for BorrowedKey<'de> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct KeyVisitor;

        impl<'de> Visitor<'de> for KeyVisitor {
            type Value = BorrowedKey<'de>;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("a JSON object key")
            }

            fn visit_borrowed_str<E>(self, value: &'de str) -> Result<Self::Value, E> {
                Ok(BorrowedKey(Cow::Borrowed(value)))
            }

            fn visit_str<E>(self, value: &str) -> Result<Self::Value, E> {
                Ok(BorrowedKey(Cow::Owned(value.to_owned())))
            }
        }

        deserializer.deserialize_str(KeyVisitor)
    }
}

enum ClaimAtom<'a> {
    Null,
    BoolFalse,
    Str(Cow<'a, str>),
    Other,
}

impl ClaimAtom<'_> {
    fn is_non_null(&self) -> bool {
        !matches!(self, Self::Null)
    }

    fn is_truthy(&self) -> bool {
        !matches!(self, Self::Null | Self::BoolFalse)
    }

    fn as_str(&self) -> Option<&str> {
        match self {
            Self::Str(value) => Some(value.as_ref()),
            _ => None,
        }
    }
}

impl<'de> Deserialize<'de> for ClaimAtom<'de> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct AtomVisitor;

        impl<'de> Visitor<'de> for AtomVisitor {
            type Value = ClaimAtom<'de>;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("any JSON value")
            }

            fn visit_unit<E>(self) -> Result<Self::Value, E> {
                Ok(ClaimAtom::Null)
            }

            fn visit_bool<E>(self, value: bool) -> Result<Self::Value, E> {
                Ok(if value {
                    ClaimAtom::Other
                } else {
                    ClaimAtom::BoolFalse
                })
            }

            fn visit_i64<E>(self, _: i64) -> Result<Self::Value, E> {
                Ok(ClaimAtom::Other)
            }

            fn visit_u64<E>(self, _: u64) -> Result<Self::Value, E> {
                Ok(ClaimAtom::Other)
            }

            fn visit_f64<E>(self, _: f64) -> Result<Self::Value, E> {
                Ok(ClaimAtom::Other)
            }

            fn visit_borrowed_str<E>(self, value: &'de str) -> Result<Self::Value, E> {
                Ok(ClaimAtom::Str(Cow::Borrowed(value)))
            }

            fn visit_str<E>(self, value: &str) -> Result<Self::Value, E> {
                Ok(ClaimAtom::Str(Cow::Owned(value.to_owned())))
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                while seq.next_element::<IgnoredAny>()?.is_some() {}
                Ok(ClaimAtom::Other)
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
                Ok(ClaimAtom::Other)
            }
        }

        deserializer.deserialize_any(AtomVisitor)
    }
}

impl<'de> Deserialize<'de> for JwtClaims {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct ClaimsVisitor;

        impl<'de> Visitor<'de> for ClaimsVisitor {
            type Value = JwtClaims;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("a JWT claims object")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<JwtClaims, A::Error> {
                let mut claims = JwtClaims::default();
                while let Some(BorrowedKey(key)) = map.next_key::<BorrowedKey<'de>>()? {
                    if key == "token_type" {
                        claims.token_type = match map.next_value::<ClaimAtom<'de>>()?.as_str() {
                            Some("access") => TokenType::Access,
                            Some("relay_reply" | "relay_callback" | "resource_request") => {
                                TokenType::RestrictedAmbient
                            }
                            _ => TokenType::Other,
                        };
                    } else if let Some((bit, bool_false_is_ok)) = claim_bit(&key) {
                        let atom = map.next_value::<ClaimAtom<'de>>()?;
                        let restricted = if bool_false_is_ok {
                            atom.is_truthy()
                        } else {
                            atom.is_non_null()
                        };
                        if restricted {
                            claims.restricted |= 1 << bit;
                        } else {
                            claims.restricted &= !(1 << bit);
                        }
                    } else {
                        map.next_value::<IgnoredAny>()?;
                    }
                }
                Ok(claims)
            }
        }

        deserializer.deserialize_map(ClaimsVisitor)
    }
}

struct RequestProofHeader(bool);

impl<'de> Deserialize<'de> for RequestProofHeader {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct HeaderVisitor;

        impl<'de> Visitor<'de> for HeaderVisitor {
            type Value = RequestProofHeader;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("a JWT header object")
            }

            fn visit_map<A: MapAccess<'de>>(
                self,
                mut map: A,
            ) -> Result<RequestProofHeader, A::Error> {
                let mut is_proof = false;
                while let Some(BorrowedKey(key)) = map.next_key::<BorrowedKey<'de>>()? {
                    if key == "typ" {
                        is_proof = map.next_value::<ClaimAtom<'de>>()?.as_str()
                            == Some("nyxid-resource-request+jwt");
                    } else {
                        map.next_value::<IgnoredAny>()?;
                    }
                }
                Ok(RequestProofHeader(is_proof))
            }
        }

        deserializer.deserialize_map(HeaderVisitor)
    }
}

fn decode_base64url(segment: &str) -> Option<Vec<u8>> {
    base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(segment)
        .or_else(|_| base64::engine::general_purpose::URL_SAFE.decode(segment))
        .ok()
}

fn split_jwt(token: &str) -> Option<(&str, &str)> {
    let mut parts = token.split('.');
    match (parts.next(), parts.next(), parts.next(), parts.next()) {
        (Some(header), Some(payload), Some(_), None) => Some((header, payload)),
        _ => None,
    }
}

fn is_request_proof_header(header: &str) -> bool {
    decode_base64url(header)
        .and_then(|bytes| serde_json::from_slice::<RequestProofHeader>(&bytes).ok())
        .is_some_and(|parsed| parsed.0)
}

fn decode_claims(payload: &str) -> Option<JwtClaims> {
    let bytes = decode_base64url(payload)?;
    serde_json::from_slice::<JwtClaims>(&bytes).ok()
}

/// A negative filter, never evidence of authentication. NyxID relay tokens
/// resolve to their owner's subject and RBAC at userinfo, but their authority
/// is restricted to bridge ingress/reply. Ordinary CMA authentication must not
/// turn that subject projection into a dashboard or owner-operation credential.
/// Every token that passes this filter still requires provider verification.
pub(super) fn permits_ambient_auth(token: &str) -> bool {
    if token.len() > MAX_BEARER_LEN {
        return false;
    }
    let Some((header, payload)) = split_jwt(token) else {
        return true;
    };
    if is_request_proof_header(header) {
        return false;
    }
    let Some(claims) = decode_claims(payload) else {
        return true;
    };
    claims.permits_ambient()
}

/// Negative restriction only. The provider still verifies the complete token.
/// Service-account and delegated actor tokens cannot acquire ambient org rights.
pub(super) fn permits_personal_authority(token: &str) -> bool {
    if token.len() > MAX_BEARER_LEN {
        return false;
    }
    let Some((header, payload)) = split_jwt(token) else {
        return true;
    };
    if is_request_proof_header(header) {
        return false;
    }
    let Some(claims) = decode_claims(payload) else {
        return false;
    };
    claims.permits_personal()
}

/// Negative restriction for independently retained API authority. NyxID agent
/// keys require separate service-bound introspection. Other opaque tokens cannot
/// prove an ordinary access-token shape. JWT
/// content only restricts eligibility; provider introspection authenticates
/// the exact token, current permissions, subject and expiry separately.
pub(super) fn permits_independent_commands(token: &str) -> bool {
    if super::agent_keys::is_agent_key(token) {
        return token.len() <= MAX_BEARER_LEN;
    }
    if token.len() > MAX_BEARER_LEN {
        return false;
    }
    let Some((header, payload)) = split_jwt(token) else {
        return false;
    };
    if is_request_proof_header(header) {
        return false;
    }
    let Some(claims) = decode_claims(payload) else {
        return false;
    };
    claims.permits_independent_commands()
}

pub fn bearer_token(headers: &HeaderMap) -> Option<String> {
    let mut values = headers.get_all(header::AUTHORIZATION).iter();
    let value = values.next()?.to_str().ok()?;
    if values.next().is_some() {
        return None;
    }
    let (scheme, token) = value.split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("bearer")
        || token.is_empty()
        || token != token.trim()
        || token
            .bytes()
            .any(|byte| byte.is_ascii_control() || byte == b' ')
    {
        return None;
    }
    Some(token.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exactly_one_well_formed_bearer_is_accepted() {
        let mut headers = HeaderMap::new();
        headers.insert(header::AUTHORIZATION, "Bearer token-a".parse().unwrap());
        assert_eq!(bearer_token(&headers).as_deref(), Some("token-a"));

        for invalid in [
            "Basic token-a",
            "Bearer",
            "Bearer  token-a",
            "Bearer token a",
        ] {
            headers.insert(header::AUTHORIZATION, invalid.parse().unwrap());
            assert!(bearer_token(&headers).is_none(), "accepted {invalid:?}");
        }
        headers.append(header::AUTHORIZATION, "Bearer token-b".parse().unwrap());
        assert!(bearer_token(&headers).is_none());
    }

    #[test]
    fn channel_tokens_are_refused_even_when_their_subject_has_owner_permissions() {
        for claims in [
            serde_json::json!({"sub":"owner", "permissions":["cma:*"], "relay":true}),
            serde_json::json!({"token_type":"relay_reply"}),
            serde_json::json!({"token_type":"relay_callback"}),
            serde_json::json!({"relay":false, "relay_api_key_id":"selected-key"}),
            serde_json::json!({"relay_allowed_service_ids":[]}),
            serde_json::json!({"relay_allow_all_services":false}),
            serde_json::json!({"relay":"true"}),
            serde_json::json!({"token_type":"resource_request"}),
            serde_json::json!({"nyx_request": {"version":1}}),
        ] {
            let payload = base64::engine::general_purpose::URL_SAFE_NO_PAD
                .encode(serde_json::to_vec(&claims).unwrap());
            assert!(!permits_ambient_auth(&format!(
                "header.{payload}.signature"
            )));
        }
    }

    #[test]
    fn request_proof_header_type_cannot_be_downgraded_to_an_ambient_bearer() {
        let header = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(
            serde_json::to_vec(
                &serde_json::json!({"alg":"RS256", "typ":"nyxid-resource-request+jwt"}),
            )
            .unwrap(),
        );
        let payload = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(
            serde_json::to_vec(&serde_json::json!({"sub":"owner", "permissions":["cma:*"]}))
                .unwrap(),
        );
        assert!(!permits_ambient_auth(&format!(
            "{header}.{payload}.signature"
        )));
    }

    #[test]
    fn ordinary_credentials_still_require_the_existing_provider_verifier() {
        for value in [
            "opaque",
            "unverified.payload.signature",
            "opaque.with.extra.parts",
        ] {
            assert!(permits_ambient_auth(value));
        }
        for claims in [
            serde_json::json!({"sub":"owner", "token_type":"access"}),
            serde_json::json!({"relay":false}),
            serde_json::json!({"relay":null}),
        ] {
            let payload = base64::engine::general_purpose::URL_SAFE_NO_PAD
                .encode(serde_json::to_vec(&claims).unwrap());
            assert!(permits_ambient_auth(&format!("header.{payload}.signature")));
        }
        assert!(!permits_ambient_auth(&"a".repeat(64 * 1024 + 1)));
    }

    #[test]
    fn single_pass_personal_and_independent_filters_preserve_all_exclusions() {
        let jwt = |claims: serde_json::Value| {
            let payload = base64::engine::general_purpose::URL_SAFE_NO_PAD
                .encode(serde_json::to_vec(&claims).unwrap());
            format!("e30.{payload}.sig")
        };
        assert!(permits_personal_authority("opaque"));
        assert!(!permits_personal_authority("unverified.payload.signature"));
        assert!(!permits_independent_commands("opaque"));
        assert!(permits_independent_commands("nyx_agent_key_fixture"));
        assert!(permits_personal_authority(&jwt(
            serde_json::json!({"sub":"owner","sa":false,"delegated":null,"act":null})
        )));
        for denied in [
            serde_json::json!({"sa":true}),
            serde_json::json!({"sa":"true"}),
            serde_json::json!({"delegated":true}),
            serde_json::json!({"act":{"sub":"delegate"}}),
            serde_json::json!({"relay":true}),
        ] {
            assert!(!permits_personal_authority(&jwt(denied)));
        }
        assert!(permits_independent_commands(&jwt(
            serde_json::json!({"sub":"owner","token_type":"access","cnf":null})
        )));
        for denied in [
            serde_json::json!({"token_type":"id"}),
            serde_json::json!({"token_type":"access","cnf":{"jkt":"k"}}),
            serde_json::json!({"token_type":"access","resources":[]}),
            serde_json::json!({"token_type":"access","assistant_forward":false}),
        ] {
            assert!(!permits_independent_commands(&jwt(denied)));
        }
    }
}
