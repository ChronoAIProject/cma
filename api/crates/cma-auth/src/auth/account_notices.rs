//! Identity events from NyxID: signed deliveries saying that an account,
//! a session, a token or a key no longer holds. One kind is acted on here,
//! the notice that a person was disabled or deleted. CMA can also install
//! a sink for billing-standing refresh hints.
//!
//! A receiver is sent the events of every NyxID user, so nothing is read
//! from a delivery, and nothing touches storage, before its signature has
//! been checked.
use async_trait::async_trait;
use layer2_core::account_presence::{AccountDisableNotice, AccountNoticeStore};
use layer2_core::signed_delivery::{
    signing_seconds, DeliveryIntake, DeliveryOutcome, SignedDelivery,
};
use layer2_core::SubjectId;
use ring::hmac;
use serde::Deserialize;
use std::{
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::sync::Notify;
use zeroize::Zeroizing;

use crate::credit_hint_rules::{
    credit_hint_episode, credit_hint_revision, install_credit_hint_routes, MAX_SUBJECT_BYTES,
};

const DELIVERY_ID: &str = "x-nyxid-delivery-id";
const TIMESTAMP: &str = "x-nyxid-timestamp";
const SIGNATURE: &str = "x-nyxid-signature";
const SIGNATURE_PREFIX: &str = "sha256=";
/// A delivery counts this long before and after the time it was signed.
const TOLERANCE_SECONDS: u64 = 300;
const DISABLED: &str = "user.disabled";
const STANDING_CHANGED: &str = "billing.standing_changed";

#[derive(Deserialize)]
struct Envelope {
    event_id: String,
    occurred_at: String,
    event_type: String,
    #[serde(default)]
    data: serde_json::Value,
}

/// An authenticated notification that prompts the standing owner to read again.
#[derive(Debug, PartialEq, Eq)]
pub struct CreditStandingHint {
    pub id: String,
    pub owner: SubjectId,
    pub revision: u64,
    pub restricted_since_revision: Option<u64>,
}

#[derive(Debug)]
pub struct CreditHintUnavailable;

#[async_trait]
pub trait CreditHintSink: Send + Sync {
    /// Return after durable recording, including idempotent delivery replay.
    async fn record_hint(&self, hint: CreditStandingHint) -> Result<(), CreditHintUnavailable>;
}

struct CreditHintRoute {
    service_id: String,
    sink: Arc<dyn CreditHintSink>,
}

type Secret = dyn Fn() -> Option<String> + Send + Sync;
type Clock = dyn Fn() -> SystemTime + Send + Sync;

/// Takes identity events in. The signing secret is read each time one
/// arrives and is never kept.
pub struct IdentityEventIntake {
    secret: Box<Secret>,
    notices: Option<Arc<dyn AccountNoticeStore>>,
    credit_hints: Option<CreditHintRoute>,
    recorded: Arc<Notify>,
    clock: Box<Clock>,
}

impl IdentityEventIntake {
    /// `secret` yields the secret NyxID issued for this receiver, or
    /// nothing while it cannot be read. `recorded` is notified whenever a
    /// new notice has been stored.
    pub fn new(
        secret: impl Fn() -> Option<String> + Send + Sync + 'static,
        notices: Arc<dyn AccountNoticeStore>,
        recorded: Arc<Notify>,
    ) -> Self {
        Self {
            secret: Box::new(secret),
            notices: Some(notices),
            credit_hints: None,
            recorded,
            clock: Box::new(SystemTime::now),
        }
    }

    /// The credit route can be enabled without enabling Guild account notices.
    // formal: core — Install the original credit sink and service and apply the Guild setting to the existing optional sink. | credit_hint_rules::install_credit_hint_routes
    pub fn with_credit_hints(
        mut self,
        hints: Arc<dyn CreditHintSink>,
        service_id: String,
        guild_notices_enabled: bool,
    ) -> Self {
        install_credit_hint_routes(
            &mut self.notices,
            &mut self.credit_hints,
            CreditHintRoute {
                service_id,
                sink: hints,
            },
            guild_notices_enabled,
        );
        self
    }

    #[cfg(test)]
    fn at(mut self, clock: impl Fn() -> SystemTime + Send + Sync + 'static) -> Self {
        self.clock = Box::new(clock);
        self
    }

    async fn judge(&self, delivery: SignedDelivery<'_>) -> (DeliveryOutcome, &'static str) {
        use DeliveryOutcome::{Accepted, Malformed, Unauthentic, Unavailable};
        let headers = (
            delivery.header(DELIVERY_ID),
            delivery.header(TIMESTAMP),
            delivery.header(SIGNATURE),
        );
        let (Some(delivery_id), Some(timestamp), Some(signature)) = headers else {
            return (Unauthentic, "unsigned");
        };
        let Some(secret) = (self.secret)().map(Zeroizing::new) else {
            return (Unavailable, "secret_unavailable");
        };
        if secret.is_empty() {
            return (Unavailable, "secret_unavailable");
        }
        if !signed(&secret, timestamp, delivery.body, signature) {
            return (Unauthentic, "bad_signature");
        }
        drop(secret);
        // From here on the delivery is NyxID's own.
        let Some(signed_at) = signing_seconds(timestamp) else {
            return (Malformed, "malformed");
        };
        let now = (self.clock)()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        if now.abs_diff(signed_at) > TOLERANCE_SECONDS {
            return (Unauthentic, "stale");
        }
        let Ok(envelope) = serde_json::from_slice::<Envelope>(delivery.body) else {
            return (Malformed, "malformed");
        };
        let canonical =
            |id: &str| uuid::Uuid::parse_str(id).is_ok_and(|uuid| uuid.to_string() == id);
        if envelope.event_id != delivery_id || !canonical(&envelope.event_id) {
            return (Malformed, "malformed");
        }
        if envelope.event_type == STANDING_CHANGED {
            let Some(route) = self.credit_hints.as_ref() else {
                return (Accepted, "ignored");
            };
            let Some(hint) = credit_hint(envelope.event_id, &envelope.data, &route.service_id)
            else {
                return (Malformed, "malformed");
            };
            return match route.sink.record_hint(hint).await {
                Ok(()) => (Accepted, "credit_hint_recorded"),
                Err(_) => (Unavailable, "store_unavailable"),
            };
        }
        let Some(notices) = self
            .notices
            .as_ref()
            .filter(|_| envelope.event_type == DISABLED)
        else {
            return (Accepted, "ignored");
        };
        let subject = envelope.data.get("user_id").and_then(|id| id.as_str());
        let subject = subject.filter(|id| !id.is_empty() && id.len() <= MAX_SUBJECT_BYTES);
        let (Some(subject), Some(disabled_at)) = (subject, whole_seconds(&envelope.occurred_at))
        else {
            return (Malformed, "malformed");
        };
        let notice = AccountDisableNotice {
            notice_id: envelope.event_id,
            subject: SubjectId::new(subject),
            disabled_at,
        };
        match notices.record(&notice).await {
            Ok(true) => {
                self.recorded.notify_one();
                (Accepted, "recorded")
            }
            Ok(false) => (Accepted, "repeated"),
            Err(_) => (Unavailable, "store_unavailable"),
        }
    }
}

// formal: blocked — Decode the signed billing hint. | serde_json and standard decimal conversion | Pass the original strings and the decoded revision and episode to credit_hint_revision and credit_hint_episode. | signed_cma_credit_hint_has_a_separate_sink_when_guild_notices_are_off
fn credit_hint(
    id: String,
    data: &serde_json::Value,
    service_id: &str,
) -> Option<CreditStandingHint> {
    let service = data.get("service_id")?.as_str()?;
    let owner = data.get("user_id")?.as_str()?;
    let input = data.get("standing_revision")?;
    let canonical;
    let (revision, spelling) = if let Some(decimal) = input.as_str() {
        let revision: i64 = decimal.parse().ok()?;
        canonical = revision.to_string();
        (revision, Some((decimal, canonical.as_str())))
    } else {
        (input.as_i64()?, None)
    };
    let revision = credit_hint_revision(service, service_id, owner.as_bytes(), revision, spelling)?;
    // The episode is advisory on a delivery. The standing read authorizes any action.
    let restricted_since_revision = data
        .get("restricted_since_revision")
        .and_then(serde_json::Value::as_str)
        .and_then(|decimal| {
            let episode: u64 = decimal.parse().ok()?;
            credit_hint_episode(revision, episode, decimal, &episode.to_string())
        });
    Some(CreditStandingHint {
        id,
        owner: SubjectId::new(owner),
        revision,
        restricted_since_revision,
    })
}

/// Whether `signature` is the HMAC-SHA256 of the timestamp, a period and
/// the body exactly as it arrived, keyed with the secret's UTF-8 bytes and
/// written as `sha256=` and hex. The comparison takes the same time
/// whatever the signature.
fn signed(secret: &str, timestamp: &str, body: &[u8], signature: &str) -> bool {
    let Some(hex) = signature.strip_prefix(SIGNATURE_PREFIX) else {
        return false;
    };
    let Some(tag) = unhex(hex) else {
        return false;
    };
    let key = hmac::Key::new(hmac::HMAC_SHA256, secret.as_bytes());
    let mut message = Vec::with_capacity(timestamp.len() + 1 + body.len());
    message.extend_from_slice(timestamp.as_bytes());
    message.push(b'.');
    message.extend_from_slice(body);
    hmac::verify(&key, &message, &tag).is_ok()
}

fn unhex(hex: &str) -> Option<[u8; 32]> {
    let bytes = hex.as_bytes();
    if bytes.len() != 64 {
        return None;
    }
    let digit = |byte: u8| match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
    };
    let mut tag = [0; 32];
    for (index, pair) in bytes.chunks_exact(2).enumerate() {
        tag[index] = digit(pair[0])? << 4 | digit(pair[1])?;
    }
    Some(tag)
}

/// An RFC 3339 time, with any offset or fraction, in the model's format:
/// UTC to the whole second.
fn whole_seconds(stamp: &str) -> Option<String> {
    let millis = bson::DateTime::parse_rfc3339_str(stamp)
        .ok()?
        .timestamp_millis();
    let seconds = u64::try_from(millis.div_euclid(1000)).ok()?;
    Some(layer2_core::rfc3339_at(
        UNIX_EPOCH + Duration::from_secs(seconds),
    ))
}

#[async_trait]
impl DeliveryIntake for IdentityEventIntake {
    async fn deliver(&self, delivery: SignedDelivery<'_>) -> DeliveryOutcome {
        let (outcome, reason) = self.judge(delivery).await;
        metrics::counter!("cma_identity_event_deliveries_total", "outcome" => reason).increment(1);
        outcome
    }
}

#[cfg(test)]
#[path = "account_notices_tests.rs"]
mod tests;
