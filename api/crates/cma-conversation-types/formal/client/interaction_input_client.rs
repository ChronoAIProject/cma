use cma_conversation_types::sandbox::agent_io::checked::{
    first_input_event, input_from_text, AgentContentValue, AgentInputValue,
};

verus! {

pub fn check_input_from_text(text: String) {
    let ghost original = text;
    let result = input_from_text::<u8>(text);
    let ghost exact = result.task_acceptance is None
        && result.content@.len() == 1
        && result.content@[0] == (AgentContentValue::Text { text: original });
    assert(exact); // checks input_text_rule with check_input_from_text in boundary::records::input_preserves_text_and_selects_earliest_event
}

pub fn check_earliest_input_event(input: &AgentInputValue<u8>) {
    let selected = first_input_event(input);
    let ghost present = exists|i: int| 0 <= i < input.content@.len()
        && (#[trigger] input.content@[i]) is ExternalEvent;

    let ghost agrees = match selected {
        None => !present,
        Some(value) => exists|i: int| 0 <= i < input.content@.len()
            && (#[trigger] input.content@[i]) == (AgentContentValue::ExternalEvent { context: *value })
            && (forall|j: int| 0 <= j < i ==> !(#[trigger] input.content@[j] is ExternalEvent)),
    };
    assert(agrees); // checks earliest_input_event with check_earliest_input_event in boundary::records::input_preserves_text_and_selects_earliest_event
}

}
