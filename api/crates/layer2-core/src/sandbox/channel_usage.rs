//! Explicit channel facts never establish channel authority or change creation
//! provenance. Only a trusted, separately authorized bridge transaction may
//! submit these mutations; no public request is deserialized into this port.

use serde::{Deserialize, Serialize};

use crate::resource_access::{ResourceAccessSnapshot, ResourceActor, ResourcePolicyFence};
use crate::sandbox::store::SandboxStoreError;
use crate::sandbox::{same_agent_creation_provenance, AgentCreationProvenance};

mod active_rules;
mod actor_rules;
mod detachment;
mod event_rules;
pub(super) mod history_rules;
mod mutation_rules;
mod ownership_rules;
mod policy_rules;
mod read_rules;
mod service;
mod state_rules;
pub(super) mod state_equality;
mod transition;
mod types;
mod validation_rules;
#[cfg(verus_keep_ghost)]
include!("channel_usage/active_exports_spec.rs");
#[cfg(verus_keep_ghost)]
include!("channel_usage/actor_exports_spec.rs");

pub use detachment::plan_retained_channel_detachment;
#[cfg(verus_keep_ghost)]
include!("channel_usage/event_exports_spec.rs");
#[cfg(verus_keep_ghost)]
include!("channel_usage/history_exports_spec.rs");
#[cfg(verus_keep_ghost)]
include!("channel_usage/mutation_exports_spec.rs");
#[cfg(verus_keep_ghost)]
include!("channel_usage/ownership_exports_spec.rs");
#[cfg(verus_keep_ghost)]
include!("channel_usage/policy_exports_spec.rs");
#[cfg(verus_keep_ghost)]
include!("channel_usage/read_exports_spec.rs");
#[cfg(verus_keep_ghost)]
include!("channel_usage/validation_exports_spec.rs");
pub use service::{AgentChannelUsageReading, AgentChannelUsageService};
pub use state_rules::MAX_ACTIVE_CHANNEL_BINDINGS;
#[cfg(verus_keep_ghost)]
include!("channel_usage/state_exports_spec.rs");
#[cfg(verus_keep_ghost)]
include!("channel_usage/state_equality_exports_spec.rs");
pub use transition::{plan_channel_usage, ChannelUsageMutation};
pub use types::{ChannelBindingChangeReason, ChannelBindingReference, ChannelUsageChange};

// formal: no decision — Borrow the Sandbox ID, creation time and optional policy revision.
fn observe_channel_policy(snapshot: &ResourceAccessSnapshot) -> policy_rules::ChannelPolicyFence<'_> {
    policy_rules::ChannelPolicyFence {
        sandbox: snapshot.lineage.sandbox.id.as_str(),
        created_at: &snapshot.lineage.sandbox.created_at,
        revision: snapshot.policy.as_ref().map(|policy| policy.revision),
    }
}

impl ChannelBindingReference {
    // formal: core — Borrow all five binding fields through the verified projection. | sandbox::channel_usage::ownership_rules::channel_binding_identity
    fn identity(&self) -> ownership_rules::ChannelBindingIdentity<'_> {
        ownership_rules::channel_binding_identity(self)
    }

    pub fn validate(&self) -> Result<(), SandboxStoreError> {
        if !validation_rules::retained_channel_reference(self.identity()) {
            return Err(invalid());
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActiveChannelBinding {
    pub reference: ChannelBindingReference,
    pub attached_at: String,
    pub first_used_at: Option<String>,
    pub last_used_at: Option<String>,
}

/// Safe for an already authorized broad projection: no bridge, partition,
/// binding, sender or external chat identifiers appear here.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChannelUsageSummary {
    pub active: bool,
    pub has_history: bool,
    pub first_used_at: Option<String>,
    pub last_used_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentChannelUsageState {
    pub schema_version: u16,
    pub creation: AgentCreationProvenance,
    pub revision: u64,
    pub active_bindings: Vec<ActiveChannelBinding>,
    pub first_used_at: Option<String>,
    pub last_used_at: Option<String>,
    pub last_changed_at: Option<String>,
}

impl AgentChannelUsageState {
    // formal: no decision — Borrow the retained state fields outside the creation provenance record.
    fn retained_fields<'a>(
        &'a self,
        active: &'a [state_equality::ChannelActiveEntry<'a>],
    ) -> state_equality::ChannelStateFields<'a> {
        state_equality::ChannelStateFields {
            schema_version: self.schema_version,
            revision: self.revision,
            active,
            first_used_at: self.first_used_at.as_deref(),
            last_used_at: self.last_used_at.as_deref(),
            last_changed_at: self.last_changed_at.as_deref(),
        }
    }

    // formal: no decision — Borrow each active binding and its three timestamps in their retained order.
    fn retained_active(&self) -> Vec<state_equality::ChannelActiveEntry<'_>> {
        self.active_bindings
            .iter()
            .map(|binding| state_equality::ChannelActiveEntry {
                reference: binding.reference.identity(),
                attached_at: &binding.attached_at,
                first_used_at: binding.first_used_at.as_deref(),
                last_used_at: binding.last_used_at.as_deref(),
            })
            .collect()
    }

    // formal: core — Compare canonical creation provenance and all ordered state fields. | sandbox::channel_usage::state_equality::same_channel_state
    pub(in crate::sandbox) fn same_retained_state(&self, other: &Self) -> bool {
        same_agent_creation_provenance(&self.creation, &other.creation)
            && state_equality::same_channel_state(
                self.retained_fields(&self.retained_active()),
                other.retained_fields(&other.retained_active()),
            )
    }

    // formal: no decision — Preserve the order and every field of the retained reference list.
    fn binding_identities(&self) -> Vec<ownership_rules::ChannelBindingIdentity<'_>> {
        self.active_bindings
            .iter()
            .map(|active| active.reference.identity())
            .collect()
    }

    pub fn empty(creation: AgentCreationProvenance) -> Self {
        Self {
            schema_version: 1,
            creation,
            revision: 0,
            active_bindings: vec![],
            first_used_at: None,
            last_used_at: None,
            last_changed_at: None,
        }
    }

    pub fn summary(&self) -> ChannelUsageSummary {
        let (active, has_history) =
            state_rules::channel_state_flags(self.revision, self.active_bindings.len());
        ChannelUsageSummary {
            active,
            has_history,
            first_used_at: self.first_used_at.clone(),
            last_used_at: self.last_used_at.clone(),
        }
    }

    pub fn validate(&self) -> Result<(), SandboxStoreError> {
        if !state_rules::channel_state_header(
            self.schema_version,
            self.revision,
            self.active_bindings.len(),
            self.first_used_at.is_some(),
            self.last_changed_at.is_some(),
        ) || !ordered_usage(
            &self.first_used_at,
            &self.last_used_at,
            &self.creation.agent_created_at,
            self.last_changed_at.as_deref(),
        ) {
            return Err(corrupt());
        }
        if self
            .last_changed_at
            .as_ref()
            .is_some_and(|at| !ordered(&self.creation.agent_created_at, at))
        {
            return Err(corrupt());
        }
        let decode = crate::seconds_from_rfc3339;
        let creation = decode(&self.creation.agent_created_at);
        let changed = self.last_changed_at.as_deref().and_then(decode);
        let aggregate_first = self.first_used_at.as_deref().and_then(decode);
        let aggregate_last = self.last_used_at.as_deref().and_then(decode);
        let mut seen = Vec::with_capacity(self.active_bindings.len());
        for binding in &self.active_bindings {
            binding.reference.validate().map_err(|_| corrupt())?;
            let id = binding.reference.binding_id.as_str();
            if !active_rules::active_channel_id_absent(&seen, id)
                || !active_rules::active_channel_timeline(active_rules::ActiveChannelTimes {
                    creation,
                    changed,
                    attached: decode(&binding.attached_at),
                    first: binding.first_used_at.as_deref().map(decode),
                    last: binding.last_used_at.as_deref().map(decode),
                    aggregate_first,
                    aggregate_last,
                })
            {
                return Err(corrupt());
            }
            seen.push(id);
        }
        Ok(())
    }
}

/// Immutable, paginated audit evidence. Both snapshots are bounded; historical
/// events are separate records and are never truncated when a binding detaches.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChannelUsageEvent {
    pub operation_id: String,
    pub fingerprint: String,
    pub actor: ResourceActor,
    pub at: String,
    /// Detach/reset/rebind time for the outgoing binding. Its reference and
    /// first/last use remain in `before`, even after the bridge is retired.
    pub detached_at: Option<String>,
    pub reason: ChannelBindingChangeReason,
    pub change: ChannelUsageChange,
    /// Previous generation for Attach/Replace, or the exact detached binding
    /// for a real historical Use accepted under DrainOriginal.
    pub predecessor: Option<ChannelBindingReference>,
    pub before: AgentChannelUsageState,
    pub after: AgentChannelUsageState,
}

impl ChannelUsageEvent {
    // formal: no decision — Borrow every text field and the optional predecessor of this receipt.
    fn retained_event_fields(&self) -> state_equality::ChannelEventFields<'_> {
        state_equality::ChannelEventFields {
            operation: &self.operation_id,
            fingerprint: &self.fingerprint,
            at: &self.at,
            detached_at: self.detached_at.as_deref(),
            predecessor: self.predecessor.as_ref().map(ChannelBindingReference::identity),
        }
    }

    // formal: core — Compare exact receipt fields, actor, reason, change, and both retained states. | sandbox::channel_usage::state_equality::same_channel_event_fields
    pub fn same_retained_event(&self, other: &Self) -> bool {
        state_equality::same_channel_event_fields(
            self.retained_event_fields(),
            other.retained_event_fields(),
        )
            && actor_rules::same_channel_actor(&self.actor, &other.actor)
            && event_rules::same_channel_reason(self.reason, other.reason)
            && event_rules::same_channel_change(&self.change, &other.change)
            && self.before.same_retained_state(&other.before)
            && self.after.same_retained_state(&other.after)
    }

    pub fn validate(&self) -> Result<(), SandboxStoreError> {
        if !digest(&self.operation_id) || !digest(&self.fingerprint) {
            return Err(corrupt());
        }
        if self.detached_at.as_deref() != event_rules::channel_detached_time(&self.change, &self.at)
        {
            return Err(corrupt());
        }
        if self.fingerprint
            != hash(&(
                "channel-usage-input-v1",
                &self.before.creation,
                self.before.revision,
                &self.actor,
                &self.change,
                self.reason,
            ))
        {
            return Err(corrupt());
        }
        self.before.validate()?;
        self.after.validate()?;
        let after = transition::apply(
            &self.before,
            &self.change,
            &self.at,
            self.reason,
            self.predecessor.as_ref(),
        )
        .map_err(|_| corrupt())?;
        if !after.same_retained_state(&self.after) || !actor_rules::valid_actor(&self.actor) {
            return Err(corrupt());
        }
        if let ResourceActor::Channel { bridge_id, .. } = &self.actor {
            use ownership_rules::{
                channel_actor_owns_introduced, channel_actor_owns_target, ChannelExistingAction,
            };
            let owns = match &self.change {
                ChannelUsageChange::Attach { binding }
                | ChannelUsageChange::Replace { binding, .. } => {
                    channel_actor_owns_introduced(bridge_id, binding.identity())
                }
                ChannelUsageChange::Use { binding_id } => channel_actor_owns_target(
                    bridge_id,
                    binding_id,
                    ChannelExistingAction::Use,
                    &self.before.binding_identities(),
                    self.predecessor
                        .as_ref()
                        .map(ChannelBindingReference::identity),
                ),
                ChannelUsageChange::Detach { binding_id } => channel_actor_owns_target(
                    bridge_id,
                    binding_id,
                    ChannelExistingAction::Detach,
                    &self.before.binding_identities(),
                    self.predecessor
                        .as_ref()
                        .map(ChannelBindingReference::identity),
                ),
            };
            if !owns {
                return Err(corrupt());
            }
        }
        Ok(())
    }
    pub fn digest(&self) -> String {
        hash(self)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StoredAgentChannelUsage {
    pub state: AgentChannelUsageState,
    pub latest_event_digest: String,
}

impl StoredAgentChannelUsage {
    pub fn validate_latest(&self, event: &ChannelUsageEvent) -> Result<(), SandboxStoreError> {
        event.validate()?;
        if !self.state.same_retained_state(&event.after)
            || self.latest_event_digest != event.digest()
        {
            return Err(corrupt());
        }
        Ok(())
    }
}

fn ordered(first: &str, last: &str) -> bool {
    state_rules::channel_timestamp_order(
        crate::seconds_from_rfc3339(first),
        crate::seconds_from_rfc3339(last),
    )
}
fn ordered_usage(
    first: &Option<String>,
    last: &Option<String>,
    start: &str,
    end: Option<&str>,
) -> bool {
    let decode = crate::seconds_from_rfc3339;
    state_rules::channel_usage_window_order(
        first.as_deref().map(decode),
        last.as_deref().map(decode),
        decode(start),
        end.and_then(decode),
    )
}

fn digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}
fn hash(value: &impl Serialize) -> String {
    crate::profiles::content_digest(value).expect("typed usage facts serialize")
}
fn invalid() -> SandboxStoreError {
    SandboxStoreError::InvalidTransaction("invalid channel usage facts")
}
fn corrupt() -> SandboxStoreError {
    SandboxStoreError::Corrupt("channel usage evidence is inconsistent".into())
}
