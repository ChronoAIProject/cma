verus! {

pub open spec fn input_text_rule<Context>(text: &String, result: &AgentInput<Context>) -> bool {
    &&& result.task_acceptance is None
    &&& result.content@ == seq![AgentContent::Text { text: *text }]
}

pub open spec fn is_event<Context>(item: AgentContent<Context>) -> bool {
    item is ExternalEvent
}

pub open spec fn event_at<Context>(input: &AgentInput<Context>, i: int, context: Context) -> bool {
    &&& 0 <= i < input.content@.len()
    &&& input.content@[i] matches AgentContent::ExternalEvent { context: stored }
    &&& stored == context
    &&& forall|j: int| 0 <= j < i ==> !is_event(input.content@[j])
}

pub open spec fn earliest_input_event<Context>(
    input: &AgentInput<Context>, result: Option<&Context>,
) -> bool {
    match result {
        Some(context) => any_earliest_event(input, *context),
        None => forall|i: int| 0 <= i < input.content@.len() ==> !is_event(input.content@[i]),
    }
}

pub open spec fn any_earliest_event<Context>(input: &AgentInput<Context>, context: Context) -> bool {
    exists|i: int| #[trigger] event_at(input, i, context)
}

pub open spec fn earliest_event_index<C>(input: &AgentInput<C>, index: int) -> bool {
    &&& 0 <= index < input.content@.len()
    &&& is_event(input.content@[index])
    &&& forall|j: int| 0 <= j < index ==> !is_event(input.content@[j])
}

pub open spec fn no_input_events<C>(input: &AgentInput<C>) -> bool {
    forall|i: int| 0 <= i < input.content@.len() ==> !is_event(input.content@[i])
}

pub open spec fn event_index_rule<C>(input: &AgentInput<C>, result: Option<usize>) -> bool {
    match result {
        Some(index) => earliest_event_index(input, index as int),
        None => no_input_events(input),
    }
}

pub open spec fn first_event_slot<C>(input: &AgentInput<C>) -> int {
    choose|index: int| #[trigger] earliest_event_index(input, index)
}

#[verifier::prophetic]
pub open spec fn first_input_event_mut_rule<C>(
    before: &AgentInput<C>, after: &AgentInput<C>, result: Option<&mut C>,
) -> bool {
    &&& after.task_acceptance == before.task_acceptance
    &&& match result {
        Some(item) => {
            let index = first_event_slot(before);
            &&& event_at(before, index, *item)
            &&& after.content@ == before.content@.update(index, AgentContent::ExternalEvent { context: *final(item) })
        },
        None => no_input_events(before) && after.content@ == before.content@,
    }
}

}
