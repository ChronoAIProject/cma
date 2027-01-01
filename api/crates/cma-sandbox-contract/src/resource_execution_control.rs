//! Neutral control port for qualified native execution.

use cma_runtime_wire::resource_execution_protocol::{
    BarrierReceiptV1, BarrierRequestV1, ContinuationV1, ExecutionCapabilities, ExecutionKey,
    ExecutionTicketV1, ProtocolError, ProtocolResult, ReceiverChallengeV1, StartObservationV1,
    StopReceiptV1,
};

#[async_trait::async_trait]
pub trait RuntimeExecutionControl: Send + Sync {
    fn capabilities(&self) -> Option<ExecutionCapabilities> {
        None
    }
    async fn challenge(&self, _execution: &ExecutionKey) -> ProtocolResult<ReceiverChallengeV1> {
        Err(ProtocolError::Unsupported)
    }
    async fn admit_start(&self, _ticket: &ExecutionTicketV1) -> ProtocolResult<StartObservationV1> {
        Err(ProtocolError::Unsupported)
    }
    async fn continue_execution(&self, _lease: &ContinuationV1) -> ProtocolResult<()> {
        Err(ProtocolError::Unsupported)
    }
    async fn install_barrier(
        &self,
        _barrier: &BarrierRequestV1,
    ) -> ProtocolResult<BarrierReceiptV1> {
        Err(ProtocolError::Unsupported)
    }
    async fn cancel(&self, _barrier: &BarrierRequestV1) -> ProtocolResult<StopReceiptV1> {
        Err(ProtocolError::Unsupported)
    }
    async fn stop_receipt(
        &self,
        _barrier: &BarrierRequestV1,
    ) -> ProtocolResult<Option<StopReceiptV1>> {
        Err(ProtocolError::Unsupported)
    }
}

#[derive(Debug, Default)]
pub struct UnsupportedExecutionControl;
impl RuntimeExecutionControl for UnsupportedExecutionControl {}
