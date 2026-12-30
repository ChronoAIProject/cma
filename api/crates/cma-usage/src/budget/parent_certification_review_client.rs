use super::*;

verus! {

fn execution(sequence: NonZeroU64) -> (out: ParentExecution)
    ensures out.owner.0@.len() == 0, out.agent.0@.len() == 0,
        out.turn_sequence@ == sequence@, out.runtime_generation@ == 1,
        out.execution_id@.len() == 0, out.producer@.len() == 0, out.protocol_version@ == 1,
{
    ParentExecution {
        owner: SubjectId(String::new()), agent: AgentId(String::new()),
        turn_sequence: sequence, runtime_generation: NonZeroU64::new(1).unwrap(),
        execution_id: String::new(), producer: String::new(),
        protocol_version: NonZeroU32::new(1).unwrap(),
    }
}

pub fn check_parent_scope() {
    let original = execution(NonZeroU64::new(1).unwrap());
    let other_turn = execution(NonZeroU64::new(2).unwrap());
    let identical = same_parent_execution(&original, &original);
    assert(identical); // checks parent_identity_rule as receipt_parent_scope with check_parent_scope in receipt_replay_requires_both_persistent_bindings
    let changed_turn = same_parent_execution(&original, &other_turn);
    assert(!changed_turn);
}

pub fn check_receipt_bytes() {
    let original = ReceiptBinding {
        execution: execution(NonZeroU64::new(1).unwrap()),
        id: String::new(),
        digest: [0; 32],
    };
    let valid = same_receipt_binding(&original, &original);
    assert(valid); // checks receipt_binding_rule as receipt_binding_bytes with check_receipt_bytes in receipt_replay_requires_both_persistent_bindings
    let changed = ReceiptBinding {
        execution: execution(NonZeroU64::new(1).unwrap()),
        id: String::new(),
        digest: [1; 32],
    };
    assert(original.digest@[0] == 0);
    assert(changed.digest@[0] == 1);
    assert(original.digest@ != changed.digest@);
    let different = same_receipt_binding(&original, &changed);
    assert(!different);
}

pub fn check_replay_action() {
    let original = ReceiptBinding {
        execution: execution(NonZeroU64::new(1).unwrap()),
        id: String::new(),
        digest: [0; 32],
    };
    let new = receipt_action(&original, &original.execution, &ReceiptSlots { parent: None, producer: None });
    assert(new == Ok(ReceiptAction::Apply));
    let both = ReceiptSlots { parent: Some(&original), producer: Some(&original) };
    let replay = receipt_action(&original, &original.execution, &both);
    assert(replay == Ok(ReceiptAction::ReadExisting)); // checks receipt_action_rule as parent_replay_action with check_replay_action in receipt_replay_requires_both_persistent_bindings
    let parent_only = ReceiptSlots { parent: Some(&original), producer: None };
    let partial = receipt_action(&original, &original.execution, &parent_only);
    assert(partial == Err(BudgetError::Unavailable));
}

}
