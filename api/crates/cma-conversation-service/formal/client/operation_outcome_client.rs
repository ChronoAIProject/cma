use vstd::prelude::*;
use cma_conversation_service::operation_outcome::rules::*;

verus! {

pub fn check_dispatch_writer<C, T>(command: C, trigger: T) {
    let scoped = dispatch_writer(WriterInput::Other, false, Some(&command), Some(&trigger));
    assert(match scoped { DispatchWriter::Command(authority) => authority == &command, _ => false }); // checks dispatch_writer_rule with operation_outcome_client::check_dispatch_writer in operation_outcome::dispatch_writer_preserves_authority_order
    let funded = dispatch_writer(WriterInput::Configure, true, Some(&command), Some(&trigger));
    assert(funded is Funded);
    let settings = dispatch_writer(WriterInput::Configure, false, Some(&command), Some(&trigger));
    assert(settings is Settings);
    let unscoped = dispatch_writer(WriterInput::Other, false, None::<u64>, None::<u64>);
    assert(unscoped is Default);
}

pub fn check_durable_outcome(sequence: u64, stored: Option<StoredOutcome<'_>>, reply: WriteReply) {
    let recovery = StoredOutcome { sequence: 7, delivery: AgentOperationDelivery::RecoveryRequired, detail: Some("held") };
    let exact = durable_outcome(7, Some(recovery), WriteReply::Confirmed);
    assert(exact is ApplyReply); // checks durable_outcome_rule with operation_outcome_client::check_durable_outcome in operation_outcome::operation_outcome_requires_exact_sequence
    let separate = durable_outcome(8, Some(recovery), WriteReply::Confirmed);
    assert(separate is Replaced);
    let held = durable_outcome(7, Some(recovery), WriteReply::Unwritten);
    assert(match held { Outcome::Recovering(Some(detail)) => detail@ == "held"@, _ => false });
    let outcome = durable_outcome(sequence, stored, reply);
    assert(outcome is Replaced <==> stored is None || stored->Some_0.sequence != sequence);
    assert(outcome is ApplyReply && stored->Some_0.delivery is RecoveryRequired ==> reply is Confirmed);
}

}
