//! Read the original Ready frame and its live attachment authority.

use cma_sandbox_adapter::hosted_acp_declaration::{
    ready_identity_matches, ready_output_missing, ready_owner_protocol_matches, ready_owners_match,
    ready_ownership_refusal, ready_uses_legacy_json_budget, ReadyOwner, ReadyOwnershipRefusal,
};
use serde::Deserialize;
use tokio_tungstenite::tungstenite::Message;

use super::output;
use crate::ingress_budget::diagnostic::make;
use crate::owner_protocol::{OwnerAcknowledgement, TransportOwner, OWNER_PROTOCOL_VERSION};
use crate::AdapterError;

#[derive(Deserialize)]
struct Ready {
    t: String,
    #[serde(rename = "wireVersion")]
    wire_version: u32,
    lanes: Vec<String>,
    #[serde(rename = "agentId")]
    agent_id: String,
    #[serde(default, rename = "outputAcknowledgement")]
    output_acknowledgement: Option<output::OutputCapability>,
    #[serde(default, rename = "managerOwnership")]
    manager_ownership: Option<OwnerAcknowledgement>,
}

// formal: no decision — Borrow the four identity fields compared by the original Wire equality.
fn owner_fields(owner: &TransportOwner) -> ReadyOwner<'_> {
    ReadyOwner {
        protocol: owner.protocol,
        agent_id: &owner.agent_id,
        instance_id: &owner.instance_id,
        epoch: owner.epoch,
    }
}

// formal: blocked — Read the Ready frame and the live owner before attaching. | WebSocket, Serde JSON and task-local authority | Use the original frame reservation, decode, identity, owner and output checks in order. | hosted::acp::tests::ready_declaration_requires_exact_version_agent_and_lanes
pub(super) fn validate_ready(
    message: Message,
    expected_agent: &str,
    json_budget: bool,
    pools: Option<&crate::hosted::retained_json::JsonPools>,
) -> crate::Result<Option<uuid::Uuid>> {
    let Message::Text(text) = message else {
        return Err(make(
            AdapterError::Rejected,
            format_args!("runtime sent a non-text Ready declaration"),
        ));
    };
    let _admission = pools
        .map(|pools| pools.admit(text.as_bytes()))
        .transpose()?;
    if ready_uses_legacy_json_budget(json_budget, pools.is_some()) {
        super::super::output_json_budget::validate(text.as_bytes())
            .map_err(super::super::output_json_budget::adapter_error)?;
    }
    let ready: Ready = serde_json::from_str(&text).map_err(|_| {
        make(
            AdapterError::Rejected,
            format_args!("runtime Ready declaration is malformed"),
        )
    })?;
    if !ready_identity_matches(
        &ready.t,
        ready.wire_version,
        &ready.agent_id,
        expected_agent,
        &ready.lanes,
    ) {
        return Err(make(
            AdapterError::Rejected,
            format_args!("runtime Ready declaration does not match the requested agent"),
        ));
    }
    let authority = crate::owner_protocol::current_authority();
    let exact_owner = match (&authority, &ready.manager_ownership) {
        (Some(authority), Some(negotiated))
            if ready_owner_protocol_matches(negotiated.protocol, OWNER_PROTOCOL_VERSION) =>
        {
            ready_owners_match(
                owner_fields(&negotiated.owner),
                owner_fields(&authority.owner()),
            )
        }
        _ => false,
    };
    match ready_ownership_refusal(
        authority.is_some(),
        ready.manager_ownership.is_some(),
        exact_owner,
        ready.output_acknowledgement.is_some(),
    ) {
        Some(ReadyOwnershipRefusal::MissingCapabilities) => {
            return Err(make(
                AdapterError::Rejected,
                format_args!("runtime lacks the exact ownership and durable output capabilities"),
            ));
        }
        Some(ReadyOwnershipRefusal::Unowned) => {
            return Err(make(
                AdapterError::Rejected,
                format_args!("runtime requires an owned attachment"),
            ));
        }
        None => (),
    }
    drop(authority);
    let output = ready
        .output_acknowledgement
        .map(|capability| capability.validate())
        .transpose()?;
    if ready_output_missing(json_budget, output.is_some()) {
        return Err(make(
            AdapterError::Rejected,
            format_args!("bounded output JSON requires retained runtime output"),
        ));
    }
    Ok(output)
}
