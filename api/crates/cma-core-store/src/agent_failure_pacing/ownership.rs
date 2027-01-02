//! One bounded advisory field; strict domain records and work custody are unchanged.
use cma_kit_mongo::integer::signed_value;
use cma_runtime_wire::owner_protocol::{OWNER_PROTOCOL_VERSION, RECEIVER_LEASE_MS};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::{
    sandbox::{Agent, Sandbox},
    AgentId,
};
use mongodb::{
    bson::{doc, Bson, DateTime, Document},
    ClientSession,
};
use serde::{Deserialize, Serialize};

use crate::CoreStore;
use query_rules::{hint_event_level, EventLevel};
use rules::{HoldAgent, HoldHint, HoldKey, HoldNumbers, HoldSandbox, HoldTime};

pub mod discovery;
pub mod query_rules;
pub mod rules;
#[cfg(test)]
mod tests;

pub const FIELD: &str = "runtime_ownership_retry_v1";
const HOLD_MS: i64 = 60_000;
pub const BUDGET: std::time::Duration = std::time::Duration::from_secs(2);

pub const SETTLED_OPERATION: &str = "agent_settled_operation";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Key {
    owner: String,
    sandbox: String,
    workspace: String,
    worktree: String,
    conversation: String,
    generation: i64,
    ready_at: String,
    attempts: i64,
    command_generation: i64,
    runtime_id: String,
    boot_id: Option<String>,
    runtime_version: String,
    provision_generation: Option<i64>,
    bound_at: String,
    high_water: i64,
}

impl Key {
    // formal: core — Capture the key only while the Agent and its Sandbox allow a hint. | BSON and Layer 2 types | Project each identity and convert each count to its stored range. | agent_failure_pacing::ownership::rules::hold_eligible
    fn capture(agent: &Agent, row: &Document, parent: &Sandbox) -> Option<Self> {
        if !eligible(agent, parent) {
            return None;
        }
        let runtime = parent.runtime.as_ref()?;
        let key = Self {
            owner: agent.owner.to_string(),
            sandbox: agent.sandbox_id.to_string(),
            workspace: agent.workspace_id.to_string(),
            worktree: agent.worktree_id.to_string(),
            conversation: agent.conversation.conversation_id.clone()?,
            generation: signed_value(agent.conversation.runtime_generation?)?,
            ready_at: agent.work.ready_at.clone(),
            attempts: agent.work.attempts.into(),
            command_generation: signed_value(super::command_generation(row)?)?,
            runtime_id: runtime.runtime_id.clone(),
            boot_id: runtime.boot_id.clone(),
            runtime_version: runtime.runtime_version.clone(),
            provision_generation: match runtime.provision_generation {
                Some(generation) => Some(signed_value(generation)?),
                None => None,
            },
            bound_at: runtime.bound_at.clone(),
            high_water: signed_value(parent.lifecycle.runtime_generation_high_water)?,
        };
        key.valid().then_some(key)
    }

    // formal: core — Check the byte length of every text and the range of every number. | UTF-8 text | Observe the original lengths and numbers. | agent_failure_pacing::ownership::rules::hold_key_valid
    fn valid(&self) -> bool {
        let texts = [
            &self.owner,
            &self.sandbox,
            &self.workspace,
            &self.worktree,
            &self.conversation,
            &self.ready_at,
            &self.runtime_id,
            &self.runtime_version,
            &self.bound_at,
        ]
        .map(String::len);
        let boot = self.boot_id.as_ref().map(String::len);
        rules::hold_key_valid(&texts, boot, &self.facts().numbers)
    }

    // formal: blocked — Borrow every field of the key. | Rust String borrow | Every text is borrowed and every number is copied unchanged. | ownership_hold::any_changed_custody_ends_the_hold
    fn facts(&self) -> HoldKey<'_> {
        HoldKey {
            owner: &self.owner,
            sandbox: &self.sandbox,
            workspace: &self.workspace,
            worktree: &self.worktree,
            conversation: &self.conversation,
            ready_at: &self.ready_at,
            runtime_id: &self.runtime_id,
            runtime_version: &self.runtime_version,
            bound_at: &self.bound_at,
            boot_id: self.boot_id.as_deref(),
            numbers: HoldNumbers {
                generation: self.generation,
                attempts: self.attempts,
                command_generation: self.command_generation,
                provision_generation: self.provision_generation,
                high_water: self.high_water,
            },
        }
    }
}

// formal: core — Allow a hint only for the exact Agent in its quiet Active Sandbox. | Layer 2 Agent and Sandbox | Project both identities, the status and each lifecycle entry. | agent_failure_pacing::ownership::rules::hold_eligible
fn eligible(agent: &Agent, parent: &Sandbox) -> bool {
    let lifecycle = &parent.lifecycle;
    rules::hold_eligible(
        &HoldAgent {
            reattachable: super::retained_recovery_eligible(agent),
            deleted: agent.deleted_at.is_some(),
            sandbox: agent.sandbox_id.as_str(),
            owner: agent.owner.as_str(),
        },
        &HoldSandbox {
            id: parent.id.as_str(),
            owner: parent.owner.as_str(),
            status: parent.status,
            runtime: parent.runtime.is_some(),
            operation: parent.in_flight_operation().is_some(),
            checkpoint_capture: lifecycle.checkpoint_capture.is_some(),
            runtime_update: lifecycle.runtime_update.is_some(),
            runtime_provision: lifecycle.runtime_provision.is_some(),
            suspended_runtime: lifecycle.suspended_runtime.is_some(),
            home_recovery: lifecycle.home_recovery.is_some(),
            unpublished_recovery: lifecycle.unpublished_recovery.is_some(),
            archive_pending: parent.retirement_archive_pending(),
        },
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Reason {
    CapabilityMissing,
    ChallengeProtocolMismatch,
    ChallengeLifetimeMismatch,
}

// formal: core — Emit one bounded event outside the request span, as a warning only when the hint could not be read. | tracing subscriber | A detached root span carries only the fixed event, the reason name and the duration. | agent_failure_pacing::ownership::query_rules::hint_event_level
fn emit(event: &'static str, reason: Option<Reason>) {
    // JSON tracing includes the current span even for parent:none events.
    // Enter a detached, field-free root so request payloads cannot be inherited.
    let root =
        tracing::error_span!(target: "ownership_retry_hint", parent: None, "ownership_retry_hint");
    if root.is_disabled() {
        return;
    }
    let _entered = root.enter();
    let reason = reason.map(|reason| match reason {
        Reason::CapabilityMissing => "capability_missing",
        Reason::ChallengeProtocolMismatch => "challenge_protocol_mismatch",
        Reason::ChallengeLifetimeMismatch => "challenge_lifetime_mismatch",
    });
    match hint_event_level(event) {
        EventLevel::Warn => tracing::warn!(target: "ownership_retry_hint", parent: None,
            event, reason, phase = "challenge", duration_ms = HOLD_MS,
            "Ownership reconnect hint unavailable"),
        EventLevel::Debug => tracing::debug!(target: "ownership_retry_hint", parent: None,
            event, reason, phase = "challenge", duration_ms = HOLD_MS,
            "Ownership reconnect hint decision"),
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Hint {
    version: i64,
    observation: String,
    reason: Reason,
    key: Key,
    owner_protocol: i64,
    receiver_lease_ms: i64,
    retry_classifier_version: i64,
    observed_at: DateTime,
    until: DateTime,
    owner_epoch: i64,
    claimed_revision: i64,
}

impl Hint {
    // formal: core — Decode only a bounded hint of the known shape, version, protocol and duration. | BSON and Serde | Measure the stored document before decoding it, then check its values, its observation and its key. | agent_failure_pacing::ownership::rules::hint_accepted
    fn read(row: &Document) -> Option<Self> {
        let value = row.get_document(FIELD).ok()?;
        let key = value.get_document("key").ok()?.len();
        let bytes = mongodb::bson::serialize_to_vec(value).ok()?.len();
        if !rules::hold_shape(value.len(), key, bytes) {
            return None;
        }
        let hint: Self = mongodb::bson::deserialize_from_document(value.clone()).ok()?;
        let facts = HoldHint {
            version: hint.version,
            classifier: hint.retry_classifier_version,
            owner_protocol: hint.owner_protocol,
            receiver_lease_ms: hint.receiver_lease_ms,
            owner_epoch: hint.owner_epoch,
            claimed_revision: hint.claimed_revision,
            observed_at_ms: hint.observed_at.timestamp_millis(),
            until_ms: hint.until.timestamp_millis(),
        };
        rules::hint_accepted(
            &facts,
            i64::from(OWNER_PROTOCOL_VERSION),
            RECEIVER_LEASE_MS as i64,
            valid_observation_id(&hint.observation),
            hint.key.valid(),
        )
        .then_some(hint)
    }

    // formal: core — Place the current time against the stored interval. | BSON dates | Read both stored dates as milliseconds. | agent_failure_pacing::ownership::rules::hold_time
    fn time(&self, now: DateTime) -> HoldTime {
        rules::hold_time(
            self.observed_at.timestamp_millis(),
            self.until.timestamp_millis(),
            now.timestamp_millis(),
        )
    }

    // formal: core — Keep a hint only while it holds now and record why any other one does not. | BSON document | Decode the stored hint, then place the time in its interval. | agent_failure_pacing::ownership::rules::hold_time
    fn current(row: &Document, now: DateTime) -> Option<Self> {
        let Some(hint) = Self::read(row) else {
            if row.contains_key(FIELD) {
                emit("malformed", None);
            }
            return None;
        };
        match hint.time(now) {
            HoldTime::Held => return Some(hint),
            HoldTime::Expired => emit("expired", Some(hint.reason)),
            HoldTime::Future => emit("malformed", Some(hint.reason)),
        }
        None
    }
}

// formal: core — Accept a lowercase 64 digit hexadecimal identity or a canonical UUID. | UTF-8 text and UUID parser | Pass the stored bytes, then compare the canonical UUID text. | agent_failure_pacing::ownership::rules::observation_named
fn valid_observation_id(value: &str) -> bool {
    rules::observation_named(
        value.as_bytes(),
        uuid::Uuid::parse_str(value).is_ok_and(|id| id.to_string() == value),
    )
}

/// Whether this row carries a hint that is worth the parent read.
// formal: core — Report the presence of a current hint. | BSON dates | Decode the stored hint and place the time in its interval. | agent_failure_pacing::ownership::rules::hold_time
pub fn hint_is_current(row: &Document, now: DateTime) -> bool {
    Hint::current(row, now).is_some()
}

/// Record that the hint could not be read within its budget.
// formal: blocked — Emit the fixed unavailable event. | tracing subscriber | The event carries no reason. | ownership_hold::a_reported_hint_names_only_its_fixed_fields
pub fn hint_unavailable() {
    emit("unavailable", None);
}

// formal: core — Hold only the exact Agent, parents and runtime that the current hint names. | BSON and Layer 2 types | Capture the current key and borrow the stored key. | agent_failure_pacing::ownership::rules::hold_key_matches
pub fn holds(row: &Document, agent: &Agent, parent: &Sandbox, now: DateTime) -> bool {
    let Some(hint) = Hint::current(row, now) else {
        return false;
    };
    let active = match Key::capture(agent, row, parent) {
        Some(key) => rules::hold_key_matches(&key.facts(), &hint.key.facts()),
        None => false,
    };
    emit(
        if active { "held" } else { "mismatched" },
        Some(hint.reason),
    );
    active
}

// formal: blocked — Keep the driver text of a failed read. | MongoDB error text | The driver formats its own error. | work_discovery_documents::an_unreachable_store_keeps_the_driver_text
fn unavailable(error: impl std::fmt::Display) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

impl CoreStore {
    /// Read one Agent beside the clock that discovery uses, including inside the claim transaction.
    // formal: blocked — Read one row and its server time within the budget. | MongoDB driver | The driver evaluates the supplied clock beside the row in the supplied session. | ownership_hold::a_current_hint_holds_only_its_exact_agent
    pub async fn agent_at_hint_time(
        &self,
        id: &AgentId,
        clock: Bson,
        session: &mut ClientSession,
    ) -> Result<Option<(Document, DateTime)>, SandboxStoreError> {
        let mut cursor = self
            .agents()
            .aggregate(vec![
                doc! {"$match": {"_id": id.as_str()}},
                doc! {"$set": {"_ownership_retry_now": clock}},
            ])
            .max_time(BUDGET)
            .session(&mut *session)
            .await
            .map_err(unavailable)?;
        if !cursor.advance(session).await.map_err(unavailable)? {
            return Ok(None);
        }
        let mut row = cursor.deserialize_current().map_err(unavailable)?;
        let now = row
            .get_datetime("_ownership_retry_now")
            .copied()
            .map_err(unavailable)?;
        row.remove("_ownership_retry_now");
        Ok(Some((row, now)))
    }
}
