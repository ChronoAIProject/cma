//! Durable receipts for standalone Agent Stop and Restart.

use layer3_adapter::wire::v4::{
    MutationProvenance, RestartAgentRequest, RestartAgentResponse, StopAgentRequest,
    StopAgentResponse,
};
use layer3_adapter::AdapterError;
use serde::{Deserialize, Serialize};

use crate::rules::{
    restart_receipt_valid, stop_receipt_valid, validate_control, ControlProvenance, ControlReply,
    ControlRequest, ControlValidation,
};

/// Persist the exact supervisor acknowledgement with the admitted receiver lineage.
/// The store checks the current lifecycle fence before reading or publishing it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
pub enum DurableAgentControlReceipt {
    Stop {
        provenance: MutationProvenance,
        response: StopAgentResponse,
    },
    Restart {
        provenance: MutationProvenance,
        response: RestartAgentResponse,
    },
}

impl DurableAgentControlReceipt {
    // formal: core — Legacy fenced receipt type and AdapterError conversion carry the proved Stop qualification into the original receipt | rules::stop_receipt_valid
    #[expect(
        clippy::result_large_err,
        reason = "Preserve the legacy adapter error and caller contract"
    )]
    pub fn stop(
        request: &StopAgentRequest,
        response: StopAgentResponse,
    ) -> Result<Self, AdapterError> {
        let provenance = validated_provenance(
            request,
            &request.request.rt_op_id,
            response.authority_fence,
            &response.receipt.rt_op_id,
        )?;
        if !stop_receipt_valid(
            &request.request.slot.0,
            &response.receipt.slot.0,
            response.receipt.live_processes,
        ) {
            return Err(AdapterError::Rejected(
                "Stop receipt did not prove the admitted slot is empty".into(),
            ));
        }
        Ok(Self::Stop {
            provenance,
            response,
        })
    }

    // formal: core — Legacy fenced receipt type and AdapterError conversion carry the proved Restart qualification into the original receipt | rules::restart_receipt_valid
    #[expect(
        clippy::result_large_err,
        reason = "Preserve the legacy adapter error and caller contract"
    )]
    pub fn restart(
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
        if !restart_receipt_valid(
            &target.agent_id.0,
            &target.conversation_id.0,
            &response.receipt.reopened.agent_id.0,
            &response.receipt.reopened.conversation_id.0,
        ) {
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

// formal: core — Legacy generic FencedRequest and wire record projection use the exact provenance rule | rules::validate_control
#[expect(
    clippy::result_large_err,
    reason = "Preserve the legacy adapter error and caller contract"
)]
fn validated_provenance<T>(
    request: &layer3_adapter::wire::FencedRequest<T>,
    requested_op: &str,
    response_fence: u64,
    received_op: &str,
) -> Result<MutationProvenance, AdapterError> {
    let missing = || {
        AdapterError::Rejected("Agent control receipt requires exact receiver provenance".into())
    };
    let provenance = request.provenance.as_ref();
    match validate_control(
        ControlRequest {
            operation: requested_op,
            fence: request.authority_fence,
        },
        ControlReply {
            operation: received_op,
            fence: response_fence,
        },
        provenance.map(|p| ControlProvenance {
            origin_fence: p.originating_fence,
            generation: p.runtime.generation,
            sandbox: &p.runtime.sandbox_id,
            home: &p.runtime.home_identity,
            boot: &p.runtime.boot_id,
            workspace: p.workspace_id.as_deref(),
        }),
    ) {
        ControlValidation::OperationMismatch => Err(AdapterError::Rejected(
            "Agent control receipt did not match the admitted operation and fence".into(),
        )),
        ControlValidation::InvalidProvenance => Err(missing()),
        ControlValidation::Valid => provenance.cloned().ok_or_else(missing),
    }
}
