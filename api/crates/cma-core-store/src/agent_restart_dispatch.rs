//! The pinned dispatch of an Agent Restart, and the relay effect that a new Restart follows.
use cma_sandbox_domain::lease::ActiveOpLease;
use layer2_core::{
    sandbox::{
        store::{AgentRestartSource, AgentStartupReady, SandboxStoreError},
        Agent, Worktree,
    },
    DeterministicKeyTree,
};
use layer3_adapter::{
    wire::v4::{
        MutationProvenance, RestartAgentPayload, RestartAgentRequest, RestartAgentResponse,
    },
    AgentOpenRequest,
};
use mongodb::bson::{deserialize_from_bson, doc, Bson, Document};
use serde::{de::DeserializeOwned, Deserialize, Serialize};

pub mod live_window;
pub mod rules;
use rules::{
    dispatch_matches, first_open, last_relay, nullable_field, settled_restart, EffectAgent,
    EffectOrigin, OpenPlace, OpenProof, OpenWitness, RelayEffect, RestartEffect, StoppedRuntime,
};

pub const PINNED_RESTART_DISPATCH: &str = "agent_restart_dispatch";
pub const SETTLED_RESTART_DISPATCH: &str = "agent_restart_open_qualification";
pub const ACTIVE_RESTART_STREAM: &str = "control_restart_stream_v1";
pub const ACTIVE_RESTART_RELAY_PREDECESSOR: &str = "control_restart_relay_predecessor";

/// The numbered lease of an Agent ends after the time of the server.
// formal: blocked — Hold the lease only before its end. | MongoDB aggregation expression and server clock | The server compares with its own time, and a row without a lease never holds. | server_conditions::a_time_condition_ends_at_its_exact_time
pub fn live_lease_expression() -> Document {
    doc! {"$gt": ["$op_lease.lease_until_ms", {"$toLong": "$$NOW"}]}
}

/// The numbered lease and the deadline of a Restart end after the time of the server.
// formal: core — Require both the numbered lease and the Restart deadline to end strictly after the server time. | BSON aggregation expression and server clock | Apply every bound of the proved plan with one server clock. | agent_restart_dispatch::live_window::restart_live_window
pub fn live_restart_expression() -> Document {
    let plan = live_window::restart_live_window();
    let bounds = plan
        .fields
        .map(|field| doc! {(plan.comparison): [field, {"$toLong": "$$NOW"}]});
    doc! {(plan.conjunction): bounds}
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PinnedRestartDispatch {
    pub operation_id: String,
    pub write_fence: u64,
    pub payload_sha256: String,
    pub payload: RestartAgentPayload,
    pub provenance: MutationProvenance,
    pub attachment: AgentOpenRequest,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stream_id: Option<uuid::Uuid>,
}

/// The effect that opened the relay which a new Restart replaces.
#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RestartRelayPredecessor {
    pub effect_id: String,
    pub request_sha256: String,
    pub conversation_id: String,
    pub boot_id: String,
}

impl PinnedRestartDispatch {
    // formal: blocked — Build the request again from its pinned parts. | Runtime Wire request constructor | The fence, the payload and the provenance are copied unchanged. | restart_dispatch::a_pinned_restart_sends_its_original_request
    pub fn request(&self) -> RestartAgentRequest {
        RestartAgentRequest::new_v4(
            self.write_fence,
            self.payload.clone(),
            self.provenance.clone(),
        )
    }

    // formal: core — Report whether this dispatch belongs to the running Restart of its Agent. | Kit effect keys and SHA-256 | Derive the original effect key and compute both digests from the stored requests. | agent_restart_dispatch::rules::dispatch_matches
    pub fn matches(&self, agent: &Agent, lease: &ActiveOpLease) -> bool {
        let key = lease
            .effect_keys(agent.id.as_str())
            .supervisor_operation_key("restart_agent");
        let digest = layer2_core::profiles::content_digest(&self.payload).ok();
        dispatch_matches(
            &self.effect(),
            &lease.observe(),
            &effect_agent(agent),
            key.as_str(),
            digest.as_deref(),
            || self.attachment.has_valid_sha256(),
        )
    }

    // formal: blocked — Borrow the compared parts of one pinned Restart. | Runtime Wire request types | Each text is borrowed and each number is copied unchanged. | restart_dispatch::relay_successor_refuses_a_different_slot_or_stop_identity
    pub(crate) fn effect(&self) -> RestartEffect<'_> {
        RestartEffect {
            operation: &self.operation_id,
            write_fence: self.write_fence,
            origin: origin(&self.provenance),
            key: &self.payload.rt_op_id,
            slot: self.payload.agent.agent_id.as_str(),
            conversation: self.payload.agent.conversation_id.0.as_ref(),
            payload: &self.payload_sha256,
            attachment_key: &self.attachment.operation_id,
            attachment_slot: self.attachment.options.slot.as_str(),
            attachment_request: &self.attachment.request_sha256,
            resume: self.attachment.resume_conversation.as_deref(),
            stream: self.stream_id.map(|id| id.as_u128()),
        }
    }
}

/// The caller reads the settled receipt and checks it, because its type belongs to the service.
// formal: core — Name the relay effect that a new Restart follows. | Serde decoder | Decode the settled Restart first and the witness of the first open only without one; an unreadable field keeps its error. | agent_restart_dispatch::rules::last_relay
pub fn relay_predecessor(
    row: &Document,
    agent: &Agent,
    worktree: &Worktree,
    source: &AgentRestartSource,
    finality: impl FnOnce(
        &Document,
    ) -> Result<
        Option<(MutationProvenance, RestartAgentResponse)>,
        SandboxStoreError,
    >,
    proves: impl FnOnce(&RestartAgentRequest, RestartAgentResponse) -> bool,
) -> Result<Option<RestartRelayPredecessor>, SandboxStoreError> {
    let dispatch = decode_field::<PinnedRestartDispatch>(row, SETTLED_RESTART_DISPATCH)?;
    let named = |relay: RelayEffect<'_>| RestartRelayPredecessor {
        effect_id: relay.key.to_owned(),
        request_sha256: relay.request.to_owned(),
        conversation_id: source.conversation_id.clone(),
        boot_id: source.stop.runtime.boot_id.clone(),
    };
    last_relay(
        dispatch,
        |dispatch| {
            let Some((provenance, response)) = finality(row)? else {
                return Ok(None);
            };
            let key = effect_key(
                agent,
                &dispatch.operation_id,
                provenance.originating_fence,
                "restart_agent",
            );
            let digest = layer2_core::profiles::content_digest(&dispatch.payload).ok();
            let relay = settled_restart(
                &dispatch.effect(),
                &origin(&provenance),
                &stopped(source),
                &effect_agent(agent),
                &key,
                digest.as_deref(),
                || dispatch.attachment.has_valid_sha256(),
                || proves(&dispatch.request(), response),
            );
            Ok(relay.map(named))
        },
        || first_relay(row, agent, worktree, source, named),
    )
}

// formal: core — Name the first open of an Agent as its last relay effect. | Serde decoder, BSON getters and Kit effect keys | Decode the proof and the provenance of the stored witness; a missing one names no effect. | agent_restart_dispatch::rules::first_open
fn first_relay(
    row: &Document,
    agent: &Agent,
    worktree: &Worktree,
    source: &AgentRestartSource,
    named: impl FnOnce(RelayEffect<'_>) -> RestartRelayPredecessor,
) -> Result<Option<RestartRelayPredecessor>, SandboxStoreError> {
    let Some(witness) = decode_field::<Document>(row, "startup_ready_receipt")? else {
        return Ok(None);
    };
    let Some(proof) = decode_field::<AgentStartupReady>(&witness, "proof")? else {
        return Ok(None);
    };
    let Some(provenance) = decode_field::<MutationProvenance>(&witness, "open_provenance")? else {
        return Ok(None);
    };
    let operation = witness.get_str("operation_id").unwrap_or_default();
    let key = effect_key(
        agent,
        operation,
        provenance.originating_fence,
        "open_agent_complete",
    );
    let opened = OpenWitness {
        operation,
        fence: witness.get_i64("originating_fence").ok(),
        created: witness.get_str("agent_created_at").ok(),
        request: witness.get_str("open_request_sha256").ok(),
        origin: origin(&provenance),
        proof: open_proof(&proof),
    };
    let place = OpenPlace {
        path: &worktree.path,
        branch: &worktree.branch,
        base: &worktree.base_commit,
    };
    let relay = first_open(
        &opened,
        &stopped(source),
        &effect_agent(agent),
        &place,
        &key,
    );
    Ok(relay.map(named))
}

/// Decode one optional field. A stored null is absent.
// formal: core — Decode one optional field of a row. | BSON document lookup | Hand over the stored value and whether it is null. | agent_restart_dispatch::rules::nullable_field
pub fn decode_field<T: DeserializeOwned>(
    row: &Document,
    field: &str,
) -> Result<Option<T>, SandboxStoreError> {
    let stored = row.get(field);
    nullable_field(stored, stored_null(stored))
        .map(|value| decode_value(field, value))
        .transpose()
}

// formal: blocked — Tell a stored null from every other stored value. | BSON value type | Decided by rules::nullable_field from this answer. | restart_dispatch::only_a_stored_null_is_absent
fn stored_null(value: Option<&Bson>) -> bool {
    matches!(value, Some(Bson::Null))
}

// formal: blocked — Decode one stored value. | BSON and Serde decoder | A decoder error is returned as corruption with the name of the field. | restart_dispatch::an_unreadable_field_names_itself
fn decode_value<T: DeserializeOwned>(field: &str, value: &Bson) -> Result<T, SandboxStoreError> {
    deserialize_from_bson(value.clone())
        .map_err(|error| SandboxStoreError::Corrupt(format!("invalid {field}: {error}")))
}

// formal: blocked — Derive the effect key of one operation. | Kit SHA-256 key tree | The Agent, the operation and its original fence are passed unchanged. | restart_dispatch::relay_predecessor_prefers_the_last_completed_restart_and_requires_its_boot
fn effect_key(agent: &Agent, operation: &str, fence: u64, effect: &str) -> String {
    DeterministicKeyTree::new(agent.id.as_str(), operation, fence)
        .supervisor_operation_key(effect)
        .to_string()
}

// formal: blocked — Borrow the authority of one effect. | Runtime Wire provenance | Each text is borrowed and both numbers are copied unchanged. | restart_dispatch::a_settled_restart_ran_on_the_stopped_runtime
pub(crate) fn origin(provenance: &MutationProvenance) -> EffectOrigin<'_> {
    EffectOrigin {
        fence: provenance.originating_fence,
        sandbox: &provenance.runtime.sandbox_id,
        generation: provenance.runtime.generation,
        home: &provenance.runtime.home_identity,
        boot: &provenance.runtime.boot_id,
        workspace: provenance.workspace_id.as_deref(),
    }
}

// formal: blocked — Borrow the Agent that an effect names. | Layer 2 Agent | Each text is borrowed unchanged. | restart_dispatch::relay_successor_refuses_a_different_slot_or_stop_identity
fn effect_agent(agent: &Agent) -> EffectAgent<'_> {
    EffectAgent {
        id: agent.id.as_str(),
        workspace: agent.workspace_id.as_str(),
        sandbox: agent.sandbox_id.as_str(),
        created: &agent.created_at,
        conversation: agent.conversation.conversation_id.as_deref(),
    }
}

// formal: blocked — Borrow the Stop that a new Restart follows. | Layer 2 Restart source | Each text is borrowed and both numbers are copied unchanged. | restart_dispatch::a_settled_restart_ran_on_the_stopped_runtime
fn stopped(source: &AgentRestartSource) -> StoppedRuntime<'_> {
    let runtime = &source.stop.runtime;
    StoppedRuntime {
        fence: source.stop.originating_fence,
        sandbox: runtime.sandbox_id.as_str(),
        generation: runtime.generation,
        home: &runtime.home_identity,
        boot: &runtime.boot_id,
        conversation: &source.conversation_id,
    }
}

// formal: blocked — Borrow what the runtime confirmed about the first open. | Layer 2 startup proof | Each text is borrowed and the fence is copied unchanged. | restart_dispatch::a_first_open_agrees_with_its_witness
fn open_proof(proof: &AgentStartupReady) -> OpenProof<'_> {
    OpenProof {
        agent: proof.agent_id.as_str(),
        key: &proof.effect_key,
        request: &proof.open_request_sha256,
        authority: proof.authority_fence,
        conversation: &proof.conversation_id,
        place: OpenPlace {
            path: &proof.worktree_path,
            branch: &proof.worktree_branch,
            base: &proof.worktree_base_commit,
        },
    }
}
