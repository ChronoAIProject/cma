verus! {

pub(crate) open spec fn scan_page_rule(pages: usize, allowed: bool) -> bool {
    allowed == (pages < 4096)
}

pub(crate) open spec fn page_size_rule(entries: usize, allowed: bool) -> bool {
    allowed == (entries <= 20)
}

pub(crate) open spec fn token_rule(bytes: usize, has_control: bool, replayed: bool, allowed: bool) -> bool {
    allowed == (1 <= bytes <= 4096 && !has_control && !replayed)
}

pub(crate) open spec fn effect_budget_rule(remaining: Option<u128>, budget: u128, allowed: bool) -> bool {
    allowed == (exists |span: u128| remaining == Some(span) && budget < span)
}

pub(crate) open spec fn expiry_command_rule<Provider>(
    enabled: bool, provider: Option<Provider>, command: ExpiryCommand<Provider>,
) -> bool {
    match command {
        ExpiryCommand::Idle => provider is None && !enabled,
        ExpiryCommand::MissingProvider => provider is None && enabled,
        ExpiryCommand::Claim { provider: actual, admit_new } =>
            provider == Some(actual) && admit_new == enabled,
    }
}

pub(crate) open spec fn token_length_rule(bytes: usize, allowed: bool) -> bool {
    allowed == (1 <= bytes <= 4096)
}

pub(crate) open spec fn worker_registration_rule(
    enabled: bool, has_provider: bool, blank_deployment: bool, nil_incarnation: bool,
    registration: WorkerRegistration,
) -> bool {
    let provider_ready = !enabled || has_provider;
    let identity_ready = !blank_deployment && !nil_incarnation;
    &&& (registration is Ready) == (provider_ready && identity_ready)
    &&& (registration is MissingProvider) == !provider_ready
    &&& (registration is InvalidIncarnation) == (provider_ready && !identity_ready)
}

pub(crate) open spec fn index_batch_rule(entries: usize, allowed: bool) -> bool {
    allowed == (0 < entries <= 64)
}

pub(crate) open spec fn index_name_rule(bytes: usize, has_control: bool, allowed: bool) -> bool {
    allowed == (1 <= bytes <= 128 && !has_control)
}

} // verus!
