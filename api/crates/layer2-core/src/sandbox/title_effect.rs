//! Retained custody of one automatic-title obligation per Agent lifetime.

use async_trait::async_trait;
use cma_conversation_domain::title_custody::{
    title_effect_permits, title_effect_unknown, TitleEffectHold,
};
use cma_conversation_domain::title_effect_claim::{title_effect_matches_claim, TitleClaimIdentity};
use cma_conversation_domain::title_effect_intent::{
    valid_title_effect_agent, valid_title_effect_fields, TitleEffectFields,
};
use cma_types::resource_access::digest_valid;
use serde::{Deserialize, Serialize};
use std::time::SystemTime;

use super::{
    AgentTitle, AgentTitleClaim, AgentTitleGenerationError, AgentTitleGenerationResponse,
    AgentTitleStoreError, AgentTitleTranscript,
};

/// Preparation must not send or spawn a send. Dispatch consumes the original
/// capability; durable rediscovery cannot reconstruct it. Implementations retain
/// their original frozen request, capacity permit and monotonic deadline.
#[async_trait]
pub trait PreparedAgentTitle: Send {
    fn request_digest(&self) -> &str;
    fn strategy(&self) -> &str;
    async fn dispatch(
        self: Box<Self>,
    ) -> Result<AgentTitleGenerationResponse, AgentTitleGenerationError>;
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentTitleEffectIntent {
    pub agent_id: crate::AgentId,
    pub nonce: String,
    pub holder: String,
    pub claim_token: String,
    pub acquired_ms: u64,
    pub expires_ms: u64,
    pub turn_sequence: u64,
    pub transcript_digest: String,
    pub request_digest: String,
    pub strategy: String,
}

impl AgentTitleEffectIntent {
    pub fn new(
        claim: &AgentTitleClaim,
        transcript: &AgentTitleTranscript,
        prepared: &dyn PreparedAgentTitle,
    ) -> Result<Self, AgentTitleStoreError> {
        let intent = Self {
            agent_id: claim.agent_id().clone(),
            nonce: uuid::Uuid::new_v4().to_string(),
            holder: claim.holder().into(),
            claim_token: claim.token().into(),
            acquired_ms: millis(claim.acquired_at())?,
            expires_ms: millis(claim.expires_at())?,
            turn_sequence: transcript.turn_sequence(),
            transcript_digest: crate::profiles::content_digest(&(
                transcript.turn_sequence(),
                transcript.owner_message(),
                transcript.assistant_message(),
            ))
            .map_err(|_| AgentTitleStoreError::Corrupt)?,
            request_digest: prepared.request_digest().into(),
            strategy: prepared.strategy().into(),
        };
        intent.validate()?;
        Ok(intent)
    }

    pub fn validate(&self) -> Result<(), AgentTitleStoreError> {
        let fields = TitleEffectFields {
            holder: &self.holder,
            claim_token: &self.claim_token,
            strategy: &self.strategy,
            turn_sequence: self.turn_sequence,
            acquired_ms: self.acquired_ms,
            expires_ms: self.expires_ms,
            digests_valid: digest_valid(&self.transcript_digest)
                && digest_valid(&self.request_digest),
        };
        if !valid_title_effect_agent(self.agent_id.as_str())
            || uuid::Uuid::parse_str(&self.nonce).is_err()
            || !valid_title_effect_fields(fields, super::AGENT_TITLE_CLAIM_SECONDS * 1000)
        {
            return Err(AgentTitleStoreError::Corrupt);
        }
        Ok(())
    }

    pub fn matches_claim(&self, claim: &AgentTitleClaim) -> bool {
        title_effect_matches_claim(
            TitleClaimIdentity {
                agent: self.agent_id.as_str(),
                holder: &self.holder,
                token: &self.claim_token,
                acquired_ms: self.acquired_ms,
                expires_ms: self.expires_ms,
            },
            TitleClaimIdentity {
                agent: claim.agent_id().as_str(),
                holder: claim.holder(),
                token: claim.token(),
                acquired_ms: millis(claim.acquired_at()).ok(),
                expires_ms: millis(claim.expires_at()).ok(),
            },
            claim.mode() == super::AgentTitleClaimMode::Generate,
        )
    }
}

/// Contains only a bounded sanitized title; Debug deliberately omits it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentTitleEffect {
    pub version: u32,
    pub intent: AgentTitleEffectIntent,
    pub result: Option<AgentTitle>,
}

#[derive(Clone, Default, PartialEq, Eq)]
pub enum AgentTitleEffectState {
    #[default]
    Legacy,
    Ready,
    /// An old writer attempted generation without retained provider evidence.
    LegacyUnknown,
    Retained(Box<AgentTitleEffect>),
}

impl AgentTitleEffectState {
    /// Which kind of provider evidence this record holds.
    pub(crate) fn hold(&self) -> TitleEffectHold {
        match self {
            Self::Legacy => TitleEffectHold::Untracked,
            Self::Ready => TitleEffectHold::Ready,
            Self::LegacyUnknown => TitleEffectHold::Unknown,
            Self::Retained(effect) if effect.result.is_some() => TitleEffectHold::Accepted,
            Self::Retained(_) => TitleEffectHold::Unresolved,
        }
    }
    pub fn unknown(&self) -> bool {
        title_effect_unknown(self.hold())
    }
    pub fn accepted(&self) -> Option<&AgentTitle> {
        match self {
            Self::Retained(effect) => effect.result.as_ref(),
            _ => None,
        }
    }
    /// An unresolved provider effect forbids redispatch, not the prompt-derived
    /// fallback: it sends nothing and still leaves the effect unresolved for
    /// purge finality (#2266).
    pub fn permits_title(&self, title: &AgentTitle, source: super::AgentTitleSource) -> bool {
        title_effect_permits(
            self.hold(),
            source == super::AgentTitleSource::Generated,
            source == super::AgentTitleSource::Fallback,
            self.accepted() == Some(title),
        )
    }
}

fn millis(time: SystemTime) -> Result<u64, AgentTitleStoreError> {
    time.duration_since(SystemTime::UNIX_EPOCH)
        .ok()
        .and_then(|value| u64::try_from(value.as_millis()).ok())
        .ok_or(AgentTitleStoreError::InvalidClaim)
}
