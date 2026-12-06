//! The console's attach forms as management requests: one form per source
//! type, mirroring `SourceRequest`, parsed into an [`AttachRequest`].
//!
//! Parsing is structural only; management applies the same validation as
//! REST. What an owner typed is kept for a re-render, except every secret
//! field, so an error page never carries a submitted token, key or secret.
use std::collections::HashMap;

use base64::{engine::general_purpose::STANDARD, Engine as _};
#[cfg(test)]
use cmaeg_core::channel::{AdmissionPolicy, GroupAdmission, IdentityAdmission, PartitionKey};
use cmaeg_core::channel::{CustomAttachments, CustomAuth, Platform, Secret};
use ring::rand::{SecureRandom, SystemRandom};

pub(crate) use cmaeg_console::console::form_fields::Submitted;
use cmaeg_console::console::{
    form_fields::{is_excluded, NonSecretFields},
    form_policy::{admission, partition_key},
};

use super::source_changes::{AttachCredentials, AttachRequest};
use crate::channels::{HmacSecretRequest, SourceRequest};

/// Bytes of a generated HMAC secret.
const GENERATED_BYTES: usize = 32;
const PLATFORMS: [Platform; 6] = [
    Platform::Telegram,
    Platform::Lark,
    Platform::Feishu,
    Platform::Discord,
    Platform::Slack,
    Platform::Whatsapp,
];

/// A secret the gateway generated for this attach, shown once.
pub(crate) struct Generated {
    pub key_id: String,
    pub secret: Secret,
}

pub(crate) struct Parsed {
    pub request: AttachRequest,
    pub generated: Option<Generated>,
}

/// Raw URL-encoded fields decoded strictly inside the runtime, each given at
/// most once. Secrets are extracted and stripped before crossing into the
/// pure console leaf.
struct RawFields(HashMap<String, String>);

impl RawFields {
    fn of(form: &[u8]) -> Result<Self, &'static str> {
        let mut fields = HashMap::new();
        for (name, value) in url::form_urlencoded::parse(form) {
            if fields
                .insert(name.into_owned(), value.into_owned())
                .is_some()
            {
                return Err("This form could not be read. Reload the page and try again.");
            }
        }
        Ok(Self(fields))
    }

    fn secret(&self, name: &str) -> Option<Secret> {
        self.0
            .get(name)
            .filter(|value| !value.is_empty())
            .map(|value| Secret::new(value.clone()))
    }

    fn into_non_secret(self) -> NonSecretFields {
        NonSecretFields::from_sanitized(self.0.into_iter().filter(|(name, _)| !is_excluded(name)))
    }
}

/// Decode a submitted form in the runtime and strip CSRF and secret fields
/// before passing the non-secret snapshot to the renderer.
pub(crate) fn submitted(form: &[u8]) -> Submitted {
    Submitted::from_sanitized(
        url::form_urlencoded::parse(form)
            .filter(|(name, _)| !is_excluded(name.as_ref()))
            .map(|(name, value)| (name.into_owned(), value.into_owned())),
    )
}

/// Parse a submitted attach form. The error is fixed console text.
pub(crate) fn parse(form: &[u8]) -> Result<Parsed, &'static str> {
    let raw = RawFields::of(form)?;
    let telegram_bot_token = raw.secret("telegram_bot_token");
    let telegram_webhook_secret = raw.secret("telegram_webhook_secret");
    let channel_key = raw.secret("channel_key");
    let hmac_secret = raw.secret("hmac_secret");
    let fields = raw.into_non_secret();
    let expected_version = fields
        .text("expected_version")
        .parse()
        .map_err(|_| "This form is out of date. Reload the page and try again.")?;
    let mut credentials = AttachCredentials::default();
    let mut generated = None;
    let mut partition_custom_key = None;
    let source = match fields.text("type") {
        "telegram" => {
            credentials.telegram_bot_token = telegram_bot_token;
            credentials.telegram_webhook_secret = telegram_webhook_secret;
            SourceRequest::Telegram {
                topic_lifecycle: false,
                topic_creation: false,
                message_events: false,
                channel_posts: false,
                member_join_chat_ids: None,
                bot_id: fields.required("bot_id", "Enter the bot id.")?,
                bot_username: fields.optional("bot_username"),
                admission: admission(&fields)?,
            }
        }
        "nyxid_relay" => {
            credentials.channel_key = channel_key;
            let platform = fields.text("platform");
            SourceRequest::NyxidRelay {
                issuer: fields.required("issuer", "Enter the relay issuer.")?,
                key_id: fields.required("key_id", "Enter the relay key id.")?,
                route_ids: fields.list("route_ids"),
                platform: PLATFORMS
                    .into_iter()
                    .find(|known| known.as_str() == platform)
                    .ok_or("Choose a platform.")?,
                bot_username: fields.optional("bot_username"),
                bot_id: fields.optional("bot_id"),
                trust_normalized: fields.checked("trust_normalized"),
                verify_raw_event: fields.checked("verify_raw_event"),
                lark_message_effects: None,
                lark_resources: None,
                member_join_chat_ids: None,
                admission: admission(&fields)?,
            }
        }
        "custom" => {
            let auth = match fields.text("auth") {
                "hmac" => {
                    let key_id = fields.required("key_id", "Enter the HMAC key id.")?;
                    let secret = if fields.checked("generate_secret") {
                        let secret = generate()?;
                        generated = Some(Generated {
                            key_id: key_id.clone(),
                            secret: secret.clone(),
                        });
                        Some(secret)
                    } else {
                        hmac_secret
                    };
                    if let Some(secret) = secret {
                        credentials.hmac_secrets.push(HmacSecretRequest {
                            key_id: key_id.clone(),
                            secret,
                        });
                    }
                    CustomAuth::Hmac { key_id }
                }
                "nyxid_key" => CustomAuth::NyxidKey {
                    key_hashes: fields.list("key_hashes"),
                },
                _ => return Err("Choose how the source authenticates."),
            };
            partition_custom_key = match fields.text("partition_custom_key") {
                "" => None,
                value => Some(partition_key(value).ok_or("Choose a partition key.")?),
            };
            let schema = match fields.optional("schema") {
                Some(text) => Some(
                    serde_json::from_str(&text).map_err(|_| "The event schema must be JSON.")?,
                ),
                None => None,
            };
            SourceRequest::Custom {
                auth,
                prompt_template: fields.optional("prompt_template"),
                schema,
                attachments: fields.optional("attachments_pointer").map(|pointer| {
                    CustomAttachments {
                        pointer,
                        origins: fields.list("attachments_origins"),
                    }
                }),
            }
        }
        _ => return Err("Choose a source type."),
    };
    Ok(Parsed {
        request: AttachRequest {
            expected_version,
            source,
            credentials,
            partition_custom_key,
        },
        generated,
    })
}

/// 32 random bytes, base64.
fn generate() -> Result<Secret, &'static str> {
    let mut bytes = [0u8; GENERATED_BYTES];
    SystemRandom::new().fill(&mut bytes).map_err(|_| {
        tracing::error!("console could not generate an HMAC secret");
        "A secret could not be generated. Try again."
    })?;
    Ok(Secret::new(STANDARD.encode(bytes)))
}

#[cfg(test)]
#[path = "attach_form_tests.rs"]
mod tests;
