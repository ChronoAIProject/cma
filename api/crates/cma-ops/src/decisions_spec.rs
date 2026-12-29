verus! {

pub open spec fn scan_page_rule(pages: usize, next: Option<usize>) -> bool {
    match next {
        Some(next) => pages < 4096 && next as int == pages + 1,
        None => pages >= 4096,
    }
}

pub open spec fn page_size_rule(entries: usize, allowed: bool) -> bool {
    allowed == (entries <= 20)
}

pub open spec fn token_rule(bytes: usize, has_control: bool, replayed: bool, allowed: bool) -> bool {
    allowed == (1 <= bytes <= 4096 && !has_control && !replayed)
}

pub open spec fn effect_budget_rule<E>(
    remaining: Option<u128>, budget: u128, refusal: E, result: Result<(), E>,
) -> bool {
    if exists |span: u128| remaining == Some(span) && budget < span {
        result == Ok(())
    } else {
        result == Err(refusal)
    }
}

pub open spec fn expiry_command_rule<Provider>(
    enabled: bool, provider: Option<Provider>, command: ExpiryCommand<Provider>,
) -> bool {
    match command {
        ExpiryCommand::Idle => provider is None && !enabled,
        ExpiryCommand::MissingProvider => provider is None && enabled,
        ExpiryCommand::Claim { provider: actual, admit_new } =>
            provider == Some(actual) && admit_new == enabled,
    }
}

pub open spec fn token_length_rule(bytes: usize, allowed: bool) -> bool {
    allowed == (1 <= bytes <= 4096)
}

pub open spec fn worker_registration_rule(
    enabled: bool, has_provider: bool, blank_deployment: bool, nil_incarnation: bool,
    registration: WorkerRegistration,
) -> bool {
    let provider_ready = !enabled || has_provider;
    let identity_ready = !blank_deployment && !nil_incarnation;
    &&& (registration is Ready) == (provider_ready && identity_ready)
    &&& (registration is MissingProvider) == !provider_ready
    &&& (registration is InvalidIncarnation) == (provider_ready && !identity_ready)
}

pub open spec fn index_batch_rule(entries: usize, allowed: bool) -> bool {
    allowed == (0 < entries <= 64)
}

pub open spec fn index_name_rule(bytes: usize, has_control: bool, allowed: bool) -> bool {
    allowed == (1 <= bytes <= 128 && !has_control)
}

pub open spec fn catalog_collection_rule(collections: &[&str], collection: &str, found: bool) -> bool {
    found == (exists|i: int| 0 <= i < collections@.len() && #[trigger] collections@[i]@ == collection@)
}

pub open spec fn catalog_action_rule(collections: &[&str], collection: &str, action: &str, allowed: bool) -> bool {
    allowed == (
        (collection@.len() == 0 && action@ == "listCollections"@)
        || (collection@.len() != 0 && catalog_collection_rule(collections, collection, true)
            && (action@ == "find"@ || action@ == "listIndexes"@))
    )
}

pub open spec fn orphan_scan_rule<Scanner>(enabled: bool, supplied: Option<Scanner>, scanner: Option<Scanner>) -> bool {
    match scanner {
        Some(selected) => enabled && supplied == Some(selected),
        None => !enabled || supplied is None,
    }
}

pub open spec fn backup_absence_rule<E>(absent: bool, refusal: E, result: Result<(), E>) -> bool {
    result == if absent { Ok(()) } else { Err(refusal) }
}

pub open spec fn closed_index_cursor_rule(id: i64, closed: bool) -> bool {
    closed == (id == 0)
}

pub open spec fn complete_index_rule(
    second_match: bool, sparse: Option<bool>, hidden: Option<bool>, unique_valid: bool,
    unknown_field: bool, allowed: bool,
) -> bool {
    allowed == !(second_match || sparse != Some(false) || hidden != Some(false) || !unique_valid || unknown_field)
}

pub open spec fn orphan_identity_rule(prior: bool, current: bool, unique: bool) -> bool {
    unique == (!prior && !current)
}

pub open spec fn catalog_grant_rule(collection: bool, actions: CatalogGrantActions) -> bool {
    match actions.second {
        Some(indexes) => collection && actions.first@ == "find"@ && indexes@ == "listIndexes"@,
        None => !collection && actions.first@ == "listCollections"@,
    }
}

pub open spec fn index_field_rule(field: &str, allowed: bool) -> bool {
    let identity = set!["v"@, "key"@, "name"@, "ns"@];
    let options = set!["unique"@, "hidden"@, "background"@, "sparse"@];
    allowed == identity.union(options).contains(field@)
}

pub open spec fn inventory_reset_rule(kind: InventoryErrorKind, reset: bool) -> bool {
    reset == !(kind is Other)
}

} // verus!
