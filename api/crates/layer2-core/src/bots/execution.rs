//! Durable resource orchestration. Adapters perform bounded, owner-scoped effects.
use super::*;
use crate::{sandbox::binding::ProvidedCredential, SubjectId};

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ExternalBot {
    pub id: String,
    pub name: String,
    pub platform: String,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BotKeyRole {
    Agent,
    Route,
}
#[derive(Debug)]
pub struct BotKey {
    pub id: String,
    pub value: ProvidedCredential,
    pub expires_at: String,
}
#[derive(Debug, Clone)]
pub struct BotKeyRef {
    pub id: String,
    pub role: BotKeyRole,
}
pub struct BotSecrets {
    pub agent: ProvidedCredential,
    pub route: Option<ProvidedCredential>,
}
#[derive(Debug, Clone)]
pub struct BotChannelObservation {
    pub channel: BotChannel,
    pub agent_key_hash: String,
    pub route_key_id: String,
    pub route_ids: Vec<String>,
}

/// Mutations must never be retried by the transport. With effect reservations
/// enabled, mutating calls require the persisted reservation and use its absolute
/// admission deadline. Success must mean the operation is terminal, not merely
/// queued remotely. Timeout/error/cancellation retains custody beyond lease expiry.
/// A pending removal carries the exact target after a reply or a preflight
/// refusal. Keep the operation pending and retry after releasing that invocation.
/// Enumeration must be complete and reject ambiguous ownership; a read does not
/// prove that a previously accepted mutation is terminal.
#[async_trait::async_trait]
pub trait BotExternal: Send + Sync {
    async fn available(&self, owner: &SubjectId) -> Result<Vec<ExternalBot>, BotError>;
    async fn verify(&self, bot: &Bot) -> Result<(), BotError>;
    async fn mint(&self, bot: &Bot, role: BotKeyRole) -> Result<BotKey, BotError>;
    /// All generations, restricted to this Bot's exact owner and name namespace.
    async fn keys(&self, bot: &Bot) -> Result<Vec<BotKeyRef>, BotError>;
    async fn revoke(&self, bot: &Bot, id: &str) -> Result<BotRemovalOutcome, BotError>;
    async fn retry_removal(
        &self,
        bot: &Bot,
        target: &BotRemoval,
    ) -> Result<BotRemovalOutcome, BotError>;
    async fn create_channel(
        &self,
        bot: &Bot,
        secrets: &BotSecrets,
    ) -> Result<BotChannelObservation, BotError>;
    /// Recover through the Bot's preallocated record identity, including pending creation.
    async fn channel(&self, bot: &Bot) -> Result<Option<BotChannelObservation>, BotError>;
    /// Success confirms both the retained channel and provider binding use the
    /// selected credentials. With no secrets, reconcile the retained credentials
    /// even if an earlier failed update changed the provider before persistence.
    async fn configure_channel(
        &self,
        bot: &Bot,
        current: &BotChannelObservation,
        keys: &BotCredentialSet,
        secrets: Option<&BotSecrets>,
        enabled: bool,
    ) -> Result<BotChannelObservation, BotError>;
    async fn delete_channel(
        &self,
        bot: &Bot,
        current: &BotChannelObservation,
    ) -> Result<(), BotError>;
    async fn set_callback(&self, bot: &Bot, key_id: &str, url: &str) -> Result<(), BotError>;
    async fn create_route(&self, bot: &Bot, key_id: &str) -> Result<String, BotError>;
    async fn set_route_key(&self, bot: &Bot, route: &str, key: &str) -> Result<(), BotError>;
    /// Read the exact retained route from complete, owner-scoped active inventory.
    /// Absence permits credential cleanup only; it never proves a transfer or
    /// authorizes route creation. Ambiguous or conflicting ownership is an error.
    async fn active_route_key(&self, bot: &Bot) -> Result<Option<String>, BotError>;
    /// Discover and delete routes only for the selected external bot and these
    /// owned keys. Refuse any conflicting use rather than deleting another route.
    async fn delete_routes(
        &self,
        bot: &Bot,
        key_ids: &[String],
    ) -> Result<BotRemovalOutcome, BotError>;
    async fn test(&self, bot: &Bot) -> Result<BotTestResult, BotError>;
}
