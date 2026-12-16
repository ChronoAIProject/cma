//! The producer's C4 response, checked before it becomes spending authority.
use reqwest::Url;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::time::{Duration, Instant};

pub(super) const SERVICE_ID: &str = "cma-sandbox";
pub(super) const MAX_LEASE_MS: u64 = 120_000;
pub(super) const CLOCK_SKEW_MS: u64 = 5_000;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub(crate) struct Decimal(pub(crate) u64);

impl TryFrom<String> for Decimal {
    type Error = &'static str;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        let number = value.parse::<u64>().map_err(|_| "invalid decimal string")?;
        if number > i64::MAX as u64 || number.to_string() != value {
            return Err("noncanonical decimal string");
        }
        Ok(Self(number))
    }
}

impl From<Decimal> for String {
    fn from(value: Decimal) -> Self {
        value.0.to_string()
    }
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum OwnerKind {
    User,
    Organization,
}

impl OwnerKind {
    pub(super) const fn as_str(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Organization => "organization",
        }
    }
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct OwnerRef {
    pub(crate) issuer: String,
    pub(crate) subject: String,
    pub(crate) kind: OwnerKind,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Action {
    CreateSandbox,
    ResumeSandbox,
    NewConversation,
    ContinueCompute,
    ReadHistory,
    DownloadFiles,
    DeleteSandbox,
    TopUp,
}

impl Action {
    pub(super) const fn spends(self) -> bool {
        matches!(
            self,
            Self::CreateSandbox
                | Self::ResumeSandbox
                | Self::NewConversation
                | Self::ContinueCompute
        )
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum FundingState {
    Normal,
    Grace,
    Restricted,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Reason {
    Ok,
    WithinNegativeBuffer,
    BufferExceeded,
    ServiceLimit,
    AccountSuspended,
}

impl Reason {
    const fn state(self) -> FundingState {
        match self {
            Self::Ok => FundingState::Normal,
            Self::WithinNegativeBuffer => FundingState::Grace,
            Self::BufferExceeded | Self::ServiceLimit | Self::AccountSuspended => {
                FundingState::Restricted
            }
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Standing {
    pub(crate) schema_version: u8,
    pub(crate) owner_ref: OwnerRef,
    pub(crate) account_ref: String,
    pub(crate) service_id: String,
    pub(crate) standing_revision: Decimal,
    pub(crate) policy_version: String,
    pub(crate) funding_state: FundingState,
    pub(crate) reason_code: Reason,
    pub(crate) observed_at_ms: Decimal,
    pub(crate) valid_until_ms: Decimal,
    pub(crate) allowed_actions: Vec<Action>,
    pub(crate) usage_watermark: String,
    pub(crate) top_up_url: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub(crate) enum StandingError {
    #[error("invalid financial standing response")]
    Invalid,
    #[error("financial standing unavailable")]
    Unavailable,
    #[error("financial standing revision unavailable")]
    RevisionUnavailable,
}

#[derive(Clone, Debug)]
pub(crate) struct Observation {
    pub(crate) standing: Standing,
    pub(crate) expires: Instant,
    pub(crate) fingerprint: String,
}

pub(super) struct Validation<'a> {
    pub(super) owner: &'a OwnerRef,
    pub(super) checkout_base: &'a Url,
    pub(super) return_url: &'a Url,
    pub(super) minimum_revision: Option<Decimal>,
    pub(super) wall_ms: u64,
    pub(super) monotonic: Instant,
}

impl Validation<'_> {
    pub(super) fn decode(&self, bytes: &[u8]) -> Result<Observation, StandingError> {
        let standing: Standing =
            serde_json::from_slice(bytes).map_err(|_| StandingError::Invalid)?;
        let fingerprint = self.check_decision(&standing)?;
        if self
            .minimum_revision
            .is_some_and(|minimum| minimum > standing.standing_revision)
        {
            return Err(StandingError::RevisionUnavailable);
        }
        let observed = standing.observed_at_ms.0;
        let until = standing.valid_until_ms.0;
        let length = until.checked_sub(observed).ok_or(StandingError::Invalid)?;
        if length > MAX_LEASE_MS || observed > self.wall_ms.saturating_add(CLOCK_SKEW_MS) {
            return Err(StandingError::Invalid);
        }
        let remaining = until.saturating_sub(self.wall_ms).min(length);
        let expires = self
            .monotonic
            .checked_add(Duration::from_millis(remaining))
            .ok_or(StandingError::Invalid)?;
        Ok(Observation {
            standing,
            expires,
            fingerprint,
        })
    }

    fn check_decision(&self, standing: &Standing) -> Result<String, StandingError> {
        if standing.schema_version != 1
            || &standing.owner_ref != self.owner
            || standing.service_id != SERVICE_ID
            || standing.reason_code.state() != standing.funding_state
            || !bounded(&standing.account_ref, 256)
            || !bounded(&standing.policy_version, 256)
            || !bounded(&standing.owner_ref.issuer, 256)
            || !bounded(&standing.owner_ref.subject, 256)
            || !bounded(&standing.usage_watermark, 4096)
        {
            return Err(StandingError::Invalid);
        }
        let mut actions = standing.allowed_actions.clone();
        actions.sort_unstable();
        actions.dedup();
        let restricted = standing.funding_state == FundingState::Restricted;
        let expected = if restricted { 4 } else { 8 };
        if actions.len() != expected
            || actions.len() != standing.allowed_actions.len()
            || (restricted && actions.iter().any(|action| action.spends()))
        {
            return Err(StandingError::Invalid);
        }
        check_checkout(standing, self.checkout_base, self.return_url)?;
        let bytes = serde_json::to_vec(&(
            &standing.owner_ref,
            &standing.account_ref,
            &standing.service_id,
            &standing.policy_version,
            standing.funding_state,
            standing.reason_code,
            actions,
            &standing.usage_watermark,
            &standing.top_up_url,
        ))
        .map_err(|_| StandingError::Invalid)?;
        Ok(format!("{:x}", Sha256::digest(bytes)))
    }
}

fn bounded(value: &str, max_bytes: usize) -> bool {
    !value.is_empty()
        && value.len() <= max_bytes
        && value.trim() == value
        && !value.chars().any(char::is_control)
}

fn check_checkout(standing: &Standing, base: &Url, return_url: &Url) -> Result<(), StandingError> {
    let raw = &standing.top_up_url;
    if !bounded(raw, 4096) || raw.chars().any(char::is_whitespace) {
        return Err(StandingError::Invalid);
    }
    let link = Url::parse(raw).map_err(|_| StandingError::Invalid)?;
    if link.as_str() != raw
        || link.origin() != base.origin()
        || link.scheme() != "https"
        || !link.username().is_empty()
        || link.password().is_some()
        || link.fragment().is_some()
        || !matches!(link.path(), "/billing" | "/billing/top-up")
    {
        return Err(StandingError::Invalid);
    }
    let mut seen = std::collections::BTreeSet::new();
    for (name, value) in link.query_pairs() {
        let allowed = match name.as_ref() {
            "return_to" => value == return_url.as_str(),
            "tab" => link.path() == "/billing" && value == "billing",
            "action" => link.path() == "/billing" && value == "topup",
            "ownerId" => {
                standing.owner_ref.kind == OwnerKind::Organization && value == standing.account_ref
            }
            _ => false,
        };
        if !allowed || !seen.insert(name.into_owned()) {
            return Err(StandingError::Invalid);
        }
    }
    if !seen.contains("return_to") || (link.path() == "/billing" && !seen.contains("action")) {
        return Err(StandingError::Invalid);
    }
    Ok(())
}
