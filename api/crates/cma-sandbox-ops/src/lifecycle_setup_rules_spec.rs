verus! {
pub open spec fn setup_kind_rule(public_source: bool, repository: bool, machine: bool, result: (SetupKind, bool)) -> bool {
    result.1 == machine && match result.0 {
        SetupKind::PublicRepository => public_source,
        SetupKind::Repository => !public_source && repository,
        SetupKind::EmptyWorkspace => !(public_source || repository),
    }
}
pub open spec fn first_message_source_rule(initial: bool, captured: bool, captured_only: bool, repository_profile: bool, result: FirstMessageSource) -> bool {
    match result {
        FirstMessageSource::Initial => initial,
        FirstMessageSource::Captured => !initial && captured && (captured_only || repository_profile),
        FirstMessageSource::LegacyBuilder => !initial && !captured && !captured_only && repository_profile,
        FirstMessageSource::None => !initial && ((captured_only && !captured) || (!captured_only && !repository_profile)),
    }
}

pub open spec fn admitted_first_message_source_rule(
    initial: Option<&str>, captured: Option<&str>, behavior: SetupBehavior, result: FirstMessage,
) -> bool {
    let old_repository = behavior is PromptRepository || behavior is ManagedRepository;
    match result {
        FirstMessage::Recorded(message) =>
            initial == Some(message)
            || (initial is None && !(behavior is Legacy) && captured == Some(message)),
        FirstMessage::LegacyBuilder => initial is None && captured is None && old_repository,
        FirstMessage::None =>
            initial is None && (behavior is Legacy || (captured is None && !old_repository)),
    }
}

pub open spec fn admitted_first_message_purpose_rule(
    initial: Option<&str>, purpose: MessagePurpose,
) -> bool {
    purpose is Task <==> initial is Some
}
}
