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
}
