//! Durable receipts for standalone Agent Stop and Restart.

use layer3_adapter::wire::v4::{
    MutationProvenance, RestartAgentRequest, RestartAgentResponse, StopAgentRequest,
    StopAgentResponse,
};
use layer3_adapter::AdapterError;
use serde::{Deserialize, Serialize};

/// Persist the exact supervisor acknowledgement with the admitted receiver lineage.
/// The store checks the current lifecycle fence before reading or publishing it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
#[allow(
    dead_code,
    reason = "C5 and F17 consume the published receipt during cutover"
)]
pub(crate) enum DurableAgentControlReceipt {
    Stop {
        provenance: MutationProvenance,
        response: StopAgentResponse,
    },
    Restart {
        provenance: MutationProvenance,
        response: RestartAgentResponse,
    },
}

#[allow(
    dead_code,
    reason = "C5 and F17 consume the published receipt during cutover"
)]
impl DurableAgentControlReceipt {
    pub(crate) fn stop(
        request: &StopAgentRequest,
        response: StopAgentResponse,
    ) -> Result<Self, AdapterError> {
        let provenance = validated_provenance(
            request,
            &request.request.rt_op_id,
            response.authority_fence,
            &response.receipt.rt_op_id,
        )?;
        if request.request.slot.0.is_empty()
            || response.receipt.slot != request.request.slot
            || response.receipt.live_processes != 0
        {
            return Err(AdapterError::Rejected(
                "Stop receipt did not prove the admitted slot is empty".into(),
            ));
        }
        Ok(Self::Stop {
            provenance,
            response,
        })
    }

    pub(crate) fn restart(
        request: &RestartAgentRequest,
        response: RestartAgentResponse,
    ) -> Result<Self, AdapterError> {
        let provenance = validated_provenance(
            request,
            &request.request.rt_op_id,
            response.authority_fence,
            &response.receipt.rt_op_id,
        )?;
        let target = &request.request.agent;
        if target.agent_id.0.is_empty()
            || target.conversation_id.0.is_empty()
            || response.receipt.reopened.agent_id != target.agent_id
            || response.receipt.reopened.conversation_id != target.conversation_id
        {
            return Err(AdapterError::Rejected(
                "Restart receipt did not reopen the admitted conversation".into(),
            ));
        }
        Ok(Self::Restart {
            provenance,
            response,
        })
    }
}

fn validated_provenance<T>(
    request: &layer3_adapter::wire::FencedRequest<T>,
    requested_op: &str,
    response_fence: u64,
    received_op: &str,
) -> Result<MutationProvenance, AdapterError> {
    let provenance = request.provenance.as_ref().filter(|provenance| {
        provenance.originating_fence != 0
            && provenance.originating_fence <= response_fence
            && provenance.runtime.generation != 0
            && !provenance.runtime.sandbox_id.is_empty()
            && !provenance.runtime.home_identity.is_empty()
            && !provenance.runtime.boot_id.is_empty()
            && provenance
                .workspace_id
                .as_ref()
                .is_some_and(|id| !id.is_empty())
    });
    if requested_op.is_empty()
        || requested_op != received_op
        || response_fence != request.authority_fence
    {
        return Err(AdapterError::Rejected(
            "Agent control receipt did not match the admitted operation and fence".into(),
        ));
    }
    provenance.cloned().ok_or_else(|| {
        AdapterError::Rejected("Agent control receipt requires exact receiver provenance".into())
    })
}

#[cfg(test)]
#[path = "live_agent_stopper_fixture.rs"]
mod tests;
