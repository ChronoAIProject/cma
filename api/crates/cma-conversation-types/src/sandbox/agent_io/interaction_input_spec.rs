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

}
