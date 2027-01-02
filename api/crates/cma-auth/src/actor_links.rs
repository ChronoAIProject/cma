//! Persistent sender mapping and public, secret-free status.
use layer2_core::{bots::BotError, StoreError, SubjectId};
use serde::{Deserialize, Serialize};

use super::{profile::Profile, SecretDigest};
use crate::actor_rules::{
    self, ActorAuthority, ActorLinkFacts, ActorOriginFacts, BrowserConsentFacts,
};
pub use crate::actor_rules::{ActorActivation, ActorGrantScope};

/// Supplied only after authenticating and normalizing the ingress event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventActor {
    pub binding_id: String,
    pub channel_id: String,
    pub conversation_id: String,
    pub actor_id: String,
    pub platform: String,
}
impl EventActor {
    pub fn key(&self) -> Result<String, StoreError> {
        // These values are copied from CMAEG's verified event context.  Its
        // public identifier types allow 1..=512 bytes, including sealed
        // channel pointers (the Bot Father channel is commonly 278 bytes).
        // Keep the platform bound specific to the small, enumerated wire
        // value instead of imposing the old 256-byte limit on every field.
        for (value, max_bytes) in [
            (&self.binding_id, 512),
            (&self.channel_id, 512),
            (&self.conversation_id, 512),
            (&self.actor_id, 512),
            (&self.platform, 32),
        ] {
            if value.is_empty() || value.len() > max_bytes || value.chars().any(char::is_control) {
                return Err(StoreError::Malformed("event actor is invalid".into()));
            }
        }
        let value = serde_json::to_string(self).map_err(|_| unavailable())?;
        Ok(digest("event-actor-link", &value))
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ActorCandidate {
    pub subject: SubjectId,
    pub profile: Profile,
}
#[derive(Debug, Clone, Serialize)]
pub struct ActorLinkStatus {
    pub link_id: String,
    pub revision: u64,
    pub login_url: Option<String>,
    pub candidate: Option<ActorCandidate>,
    pub grant_id: Option<String>,
}
#[derive(Debug, Clone)]
pub struct ActorGrant {
    pub grant_id: String,
    pub subject: SubjectId,
    pub credential_incarnation: String,
    pub scope: ActorGrantScope,
}

/// Retained only from a verified event and CMA's resolved provider conversation.
/// Never deserialize this structure from a model's claimed routing identifiers.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActorLinkOrigin {
    pub binding_generation: u64,
    pub provider_conversation_id: String,
    pub agent_id: layer2_core::AgentId,
    pub worktree_id: layer2_core::WorktreeId,
    pub source_event: layer2_core::sandbox::agent_io::ExternalEventContext,
    pub reply_target_ref: String,
    pub reply_expires_at: u64,
}
impl ActorLinkOrigin {
    // formal: open — Validate the source event before checking its normalized retained origin. | validate_actor_origin
    pub fn validate(&self, actor: &EventActor) -> Result<(), StoreError> {
        self.source_event.validate().map_err(|_| unavailable())?;
        ActorOriginFacts {
            binding_generation: self.binding_generation,
            provider_conversation: &self.provider_conversation_id,
            sandbox_agent: self.agent_id.as_str(),
            worktree: self.worktree_id.as_str(),
            event_channel: &self.source_event.source_id,
            actor_channel: &actor.channel_id,
            event_conversation: &self.source_event.conversation_id,
            actor_conversation: &actor.conversation_id,
            event_provider_conversation: self.source_event.provider_conversation_id.as_deref(),
            reply_ref: &self.reply_target_ref,
            reply_expires_at: self.reply_expires_at,
        }
        .validate()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActorLoginIntent {
    pub link_id: String,
    pub actor_key: String,
    pub revision: u64,
}

/// This encrypted evidence is produced only by the consumed PKCE callback.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActorBrowserConsent {
    pub attempt_digest: String,
    pub browser_digest: String,
    pub csrf_token: String,
    pub review_revision: u64,
    pub approved_at: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case", deny_unknown_fields)]
pub enum ActorWakeupState {
    Pending { retry_at: u64 },
    Claimed { holder: String, lease_until: u64 },
    Acknowledged { receipt: String },
    Cancelled,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActorWakeup {
    pub notification_id: String,
    pub state: ActorWakeupState,
}
impl ActorWakeup {
    pub fn due_at(&self) -> Option<u64> {
        match &self.state {
            ActorWakeupState::Pending { retry_at } => Some(*retry_at),
            ActorWakeupState::Claimed { lease_until, .. } => Some(*lease_until),
            _ => None,
        }
    }
}
#[derive(Clone)]
pub struct ActorWakeupNotification {
    pub notification_id: String,
    pub grant: ActorGrant,
    pub actor: EventActor,
    pub origin: ActorLinkOrigin,
    pub lease_holder: String,
}
#[derive(Debug, Clone)]
pub struct ActorWakeupCandidate {
    pub grant_id: String,
    pub notification_id: String,
}

/// Encrypted by the auth store. The confirmation secret is retained only as a hash.
#[derive(Clone)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct ActorLinkRecord {
    pub actor_key: String,
    pub actor: EventActor,
    pub link_id: String,
    pub revision: u64,
    pub expires_at: u64,
    pub subject: Option<SubjectId>,
    pub incarnation: Option<String>,
    pub profile: Profile,
    pub confirmation_digest: Option<String>,
    pub confirmation_failures: u8,
    pub active: bool,
    pub revoked: bool,
    pub renewed_at: u64,
    #[cfg_attr(not(verus_keep_ghost), serde(default))]
    pub activation: ActorActivation,
    #[cfg_attr(not(verus_keep_ghost), serde(default))]
    pub browser_consent: Option<ActorBrowserConsent>,
    #[cfg_attr(not(verus_keep_ghost), serde(default))]
    pub origin: Option<ActorLinkOrigin>,
    #[cfg_attr(not(verus_keep_ghost), serde(default))]
    pub wakeup: Option<ActorWakeup>,
}
impl std::fmt::Debug for ActorLinkRecord {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ActorLinkRecord")
            .field("link_id", &self.link_id)
            .field("revision", &self.revision)
            .field("active", &self.active)
            .field("revoked", &self.revoked)
            .finish_non_exhaustive()
    }
}
impl ActorLinkRecord {
    // formal: no decision — Borrow the stored actor authority fields.
    fn authority(&self) -> ActorAuthority<'_> {
        ActorAuthority {
            active: self.active,
            revoked: self.revoked,
            link_id: &self.link_id,
            subject: self.subject.as_ref(),
            incarnation: self.incarnation.as_deref(),
            activation: &self.activation,
        }
    }

    /// Worker leases/renewal timestamps may change without changing authority.
    // formal: core — Compare the stored authority and the event actor. | actor_rules::ActorAuthority::same_active
    pub fn same_active_authority(&self, other: &Self) -> bool {
        self.authority()
            .same_active(&other.authority(), self.actor == other.actor)
    }

    // formal: open — Read the actor identity and origin validation around the proved stored-field checks. | validate_actor_link_record
    pub fn validate(&self) -> Result<(), StoreError> {
        ActorLinkFacts {
            actor_key_matches: self.actor_key == self.actor.key()?,
            authority: self.authority(),
            revision: self.revision,
            confirmation_digest: self.confirmation_digest.as_deref(),
            consent_approved: self
                .browser_consent
                .as_ref()
                .is_some_and(|consent| consent.approved_at.is_some()),
        }
        .validate()?;
        if let Some(origin) = &self.origin {
            origin.validate(&self.actor)?;
        }
        if let Some(consent) = &self.browser_consent {
            BrowserConsentFacts {
                activation: &self.activation,
                has_subject: self.subject.is_some(),
                attempt_digest: &consent.attempt_digest,
                browser_digest: &consent.browser_digest,
                csrf_token: &consent.csrf_token,
                review_revision: consent.review_revision,
                revision: self.revision,
            }
            .validate()?;
        }
        if let Some(wakeup) = &self.wakeup {
            actor_rules::validate_wakeup(self.origin.is_some(), &wakeup.notification_id)?;
        }
        Ok(())
    }

    // formal: core — Materialize the proved grant using an owned copy of its three identity fields. | actor_rules::ActorAuthority::grant
    pub fn grant(&self) -> Result<ActorGrant, BotError> {
        let authority = self.authority();
        let grant = authority.grant().ok_or(BotError::Forbidden)?;
        Ok(ActorGrant {
            grant_id: grant.link_id.to_owned(),
            subject: grant.subject.clone(),
            credential_incarnation: grant.incarnation.to_owned(),
            scope: grant.scope,
        })
    }
}

pub use crate::actor_rules::opaque;

pub fn digest(domain: &str, value: &str) -> String {
    SecretDigest::identify(domain, value)
        .as_bytes()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}
pub fn unavailable() -> StoreError {
    StoreError::Unavailable("actor link store is unavailable".into())
}
