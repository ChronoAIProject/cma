use layer2_core::sandbox::{
    agent_io::CommandClaim, AgentLogKind, AgentOperationDelivery, AgentOperationKind,
};

use super::{rules::write_admission, Timing};

// formal: core — Select the operation label and timer from the claim and first log event. | conversation_interrupt_timing::rules::write_admission
pub fn classify_write_admission<'a>(
    claim: Option<&'a CommandClaim>,
    first: Option<&AgentLogKind>,
) -> (&'static str, Timing<'a>) {
    let fenced_interrupt = matches!(
        first,
        Some(AgentLogKind::OperationDeliveryChanged {
            operation: AgentOperationKind::Interrupt,
            state: AgentOperationDelivery::DispatchFenced,
            ..
        })
    );
    let (operation, timed_claim) = write_admission(claim, fenced_interrupt);
    (operation, Timing::new(timed_claim))
}
