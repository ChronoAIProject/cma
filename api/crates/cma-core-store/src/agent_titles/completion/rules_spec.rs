verus! {

pub open spec fn title_request_refusal_rule(
    automatic: Option<Source>, timed: bool, refusal: Option<TitleRequestRefusal>,
) -> bool {
    &&& refusal == Some(TitleRequestRefusal::UserSource) <==> automatic == Some(Source::User)
    &&& refusal == Some(TitleRequestRefusal::NoTime) <==> !timed && automatic != Some(Source::User)
}

pub open spec fn title_automatic_claim_rule<I, T, C, S>(
    mutation: &TitleMutationData<I, T, C, S>, claim: Option<&C>,
) -> bool {
    match mutation {
        TitleMutationData::Automatic { claim: bound, .. } => claim == Some(bound),
        TitleMutationData::User { .. } => claim is None,
    }
}

pub open spec fn title_without_agent_rule<I, T, C, S, O>(
    mutation: &TitleMutationData<I, T, C, S>, outcome: Option<TitleOutcomeData<O>>,
) -> bool {
    match mutation {
        TitleMutationData::Automatic { .. } => outcome == Some(TitleOutcomeData::<O>::Automatic(false)),
        TitleMutationData::User { .. } => outcome is None,
    }
}

pub open spec fn title_publication_ended_rule<I, T, C, S>(
    mutation: &TitleMutationData<I, T, C, S>, status: AgentStatus, effect: Effect<'_>, ended: bool,
) -> bool {
    ended == (mutation is Automatic && status is Deleted && !(effect is Legacy))
}

pub open spec fn title_completed_rule<O>(outcome: TitleOutcomeData<O>, completed: bool) -> bool {
    completed == (outcome == TitleOutcomeData::<O>::Automatic(true))
}

pub open spec fn title_chosen_rule<O>(outcome: TitleOutcomeData<O>, answer: Option<O>) -> bool {
    match outcome {
        TitleOutcomeData::Automatic(_) => answer is None,
        TitleOutcomeData::User(chosen) => answer == Some(chosen),
    }
}

pub open spec fn title_state_stands_rule(same_title: bool, mark: CompletionMark<'_>, stands: bool) -> bool {
    stands == (same_title && match mark {
        CompletionMark::Claim { completed } => completed,
        CompletionMark::Token { stored, written } => stored is Some && stored->0@ == written@,
    })
}

pub open spec fn title_entry_read_rule(same_entry: Option<bool>, read: TitleEntryRead) -> bool {
    match same_entry {
        Some(same) => if same { read is Written } else { read is Other },
        None => read is Missing,
    }
}

}
