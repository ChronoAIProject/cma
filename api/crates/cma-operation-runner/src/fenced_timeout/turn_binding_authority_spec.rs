verus! {

#[verifier::prophetic]
pub open spec fn binding_ancestry_answers<'a, P, C, F, G>(
    facts: &BindingAncestry<'a, P, C>, same_provider: F, same_conversation: G,
) -> bool
where
    F: Fn(&'a P, &'a P) -> bool,
    G: Fn(&'a C, &'a C) -> bool,
{
    &&& same_provider.requires(facts.provider)
    &&& (same_provider.ensures(facts.provider, true) != same_provider.ensures(facts.provider, false))
    &&& (same_provider.ensures(facts.provider, true) ==> same_conversation.requires(facts.conversation))
    &&& (same_provider.ensures(facts.provider, true)
        ==> same_conversation.ensures(facts.conversation, true)
            != same_conversation.ensures(facts.conversation, false))
}

#[verifier::prophetic]
pub open spec fn turn_binding_ancestry_result<'a, P, C, F, G>(
    facts: &BindingAncestry<'a, P, C>, same_provider: F, same_conversation: G, current: bool,
) -> bool
where
    F: Fn(&'a P, &'a P) -> bool,
    G: Fn(&'a C, &'a C) -> bool,
{
    let parent_live = facts.phase is Ready || facts.phase is Provisioning && facts.delivering_credential;
    let family = (facts.parent.binding@, facts.parent.generation, facts.parent.owner@,
        facts.parent.sandbox@, facts.parent.workspace@)
        == (facts.child.binding@, facts.child.generation, facts.child.owner@,
            facts.child.sandbox@, facts.child.workspace@);
    let exact_records = same_provider.ensures(facts.provider, true)
        && same_conversation.ensures(facts.conversation, true);
    current <==> exact_records && parent_live && facts.conversation_ready && family
}

pub open spec fn turn_binding_check_result<E>(check: BindingCheck<'_, E>, step: BindingDecision<E>) -> bool {
    match check {
        BindingCheck::Provider(Ok(())) => step is CheckConversation,
        BindingCheck::Conversation(Ok(())) => step is CompareRecords,
        BindingCheck::Provider(Err(error)) | BindingCheck::Conversation(Err(error)) =>
            step == BindingDecision::Corrupt(error),
        BindingCheck::Current(current) => {
            &&& (step is Current <==> current)
            &&& (step is Conflict <==> !current)
        }
        BindingCheck::Command(expected, observed, owner) => {
            let admitted = cma_sandbox_domain::command_parent::binding_command_rule(&expected, &observed, owner, true);
            &&& (step is Accepted <==> admitted)
            &&& (step is Invalid <==> !admitted)
        }
    }
}

pub open spec fn binding_authority_prefix(authority: &[u8]) -> bool {
    seq![b'b', b'i', b'n', b'd', b'i', b'n', b'g', b':'].is_prefix_of(authority@)
}

pub open spec fn turn_binding_source_result(source: BindingSource<'_>, route: BindingRoute) -> bool {
    match source {
        BindingSource::Reservation { proof, authority, external_event } => {
            let bound = binding_authority_prefix(authority) || external_event;
            &&& (route is CheckProof <==> proof)
            &&& (route is Invalid <==> !proof && bound)
            &&& (route is Unbound <==> !proof && !bound)
        }
        BindingSource::Retry(authority) => {
            &&& (route == BindingRoute::ReadBinding(8) <==> binding_authority_prefix(authority))
            &&& (route is NoRetry <==> !binding_authority_prefix(authority))
        }
    }
}

pub open spec fn binding_slot_matches(request: BindingSlot<'_>, row: BindingSlot<'_>) -> bool {
    (row.binding@, row.generation, row.agent@) == (request.binding@, request.generation, request.agent@)
}

pub open spec fn turn_binding_first_result(
    request: BindingSlot<'_>, rows: Seq<BindingSlot<'_>>, selected: Option<usize>,
) -> bool {
    match selected {
        Some(index) => index < rows.len() && binding_slot_matches(request, rows[index as int])
            && forall |prior: int| 0 <= prior < index ==> !binding_slot_matches(request, #[trigger] rows[prior]),
        None => forall |index: int| 0 <= index < rows.len() ==> !binding_slot_matches(request, #[trigger] rows[index]),
    }
}

pub open spec fn turn_binding_read_result<T, E>(
    read: BindingRead<T, E>, step: BindingReadStep<T, E>,
) -> bool {
    match read {
        BindingRead::Provider(Ok(Some(parent))) => step == BindingReadStep::ReadConversation(parent),
        BindingRead::Conversation(Ok(Some(row))) => step == BindingReadStep::CheckCommand(row),
        BindingRead::Provider(Ok(None)) | BindingRead::Conversation(Ok(None)) => step is NoRetry,
        BindingRead::Provider(Err(error)) | BindingRead::Conversation(Err(error)) =>
            step == BindingReadStep::Error(error),
        BindingRead::Proof(proof, outcome) => {
            &&& (step == BindingReadStep::Retry(proof) <==> outcome is Ok)
            &&& (step is NoRetry <==> outcome is Err)
        }
    }
}

pub open spec fn turn_binding_fence_result(fence: BindingFence, step: BindingFenceStep) -> bool {
    match fence {
        BindingFence::Proof { supplied } => {
            &&& (step is Lock <==> supplied)
            &&& (step is Skip <==> !supplied)
        }
        BindingFence::ParentWrite(matched) => {
            &&& (step is ReadProvider <==> matched == 1)
            &&& (step is Conflict <==> matched != 1)
        }
        BindingFence::Provider { found } => {
            &&& (step is ReadConversation <==> found)
            &&& (step is Conflict <==> !found)
        }
        BindingFence::Conversation { found } => {
            &&& (step is Validate <==> found)
            &&& (step is Conflict <==> !found)
        }
        BindingFence::Input { continuation, proof, external_event } => {
            let fresh_bound = !continuation && proof && external_event;
            &&& (step is CheckReset <==> fresh_bound)
            &&& (step is Skip <==> !fresh_bound)
        }
    }
}

pub open spec fn turn_binding_reconcile_result(observation: DeferredBinding, step: DeferredBindingStep) -> bool {
    match observation {
        DeferredBinding::Observe { deferred, ownership, owner } => {
            let claimed = !ownership || owner;
            &&& (step is Skip <==> !deferred)
            &&& (step is StaleClaim <==> deferred && !claimed)
            &&& (step is ReadProof <==> deferred && claimed)
        }
        DeferredBinding::Proof { present } => {
            &&& (step is Retry <==> present)
            &&& (step is Revoked <==> !present)
        }
        DeferredBinding::ReadFailure { corrupt } => {
            &&& (step is ParkCorrupt <==> corrupt)
            &&& (step is ReturnError <==> !corrupt)
        }
        DeferredBinding::ParentFence { matched } => {
            &&& (step is FenceOwner <==> matched)
            &&& (step is Conflict <==> !matched)
        }
        DeferredBinding::AgentFence(matched) => {
            &&& (step is Publish <==> matched == 1)
            &&& (step is Conflict <==> matched != 1)
        }
    }
}

pub open spec fn turn_binding_context_result<'a>(
    event: Option<(&'a str, Option<&'a str>)>,
    api: Option<(&'a str, Option<&'a str>)>,
    result: (Option<&'a str>, Option<&'a str>),
) -> bool {
    let (conversation, subject) = result;
    &&& (conversation is None <==> event is None)
    &&& (event matches Some((original, provider)) ==> {
        &&& (provider is None ==> conversation == Some(original))
        &&& (provider is Some ==> conversation == provider)
    })
    &&& (subject is Some <==> api matches Some((_, None)))
    &&& (api matches Some((actor, None)) ==> subject == Some(actor))
}

} // verus!
