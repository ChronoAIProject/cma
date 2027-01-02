use vstd::laws_eq::obeys_deep_eq;
use vstd::std_specs::hash::{hash_map_inv, hash_set_inv, lemma_hash_set_contains_ensures_if_obeys_deep_eq};

verus! {

broadcast use vstd::std_specs::hash::group_hash_axioms;

pub open spec fn index_list_rule(collection: &str, plan: IndexList<'_>) -> bool {
    plan.collection@ == collection@ && plan.batch_size == 64 && plan.max_time_ms == 2000
}

pub open spec fn index_read_rule<T>(collection: &str, decoded: Result<T, IndexResponseError>, action: IndexRead<'_, T>) -> bool {
    match action {
        IndexRead::Return(value) => decoded == Ok(value),
        IndexRead::Refuse => decoded == Err(IndexResponseError::Incomplete),
        IndexRead::KillAndRefuse { collection: target, cursor, max_time_ms } =>
            decoded == Err(IndexResponseError::OpenCursor(cursor)) && target@ == collection@ && max_time_ms == 2000,
    }
}

pub open spec fn index_boolean_rule(value: IndexBoolean, decoded: Option<bool>) -> bool {
    match value {
        IndexBoolean::Missing => decoded == Some(false),
        IndexBoolean::Present(value) => decoded == Some(value),
        IndexBoolean::Malformed => decoded is None,
    }
}

pub open spec fn expiry_plan_rule(plan: ExpiryPlan) -> bool {
    let store = ExpiryBudget { timeout_seconds: 5, required_seconds: 5 };
    let provider = ExpiryBudget { timeout_seconds: 20, required_seconds: 25 };
    &&& plan.claim == store
    &&& plan.steps@[0] == ExpiryStep::Delete(provider)
    &&& plan.steps@[1] == ExpiryStep::Observe(provider)
    &&& plan.steps@[2] is RequireIndependentAbsence
    &&& plan.steps@[3] == ExpiryStep::Save(store)
}

pub open spec fn expiry_deadline_rule(now_ns: i128, deadline: Option<i128>) -> bool {
    match deadline {
        Some(deadline) => deadline as int == now_ns as int + 60_000_000_000,
        None => now_ns as int + 60_000_000_000 > i128::MAX as int,
    }
}

pub open spec fn epoch_parts_rule(instant_ns: i128, parts: Option<EpochParts>) -> bool {
    let absolute = if instant_ns < 0 { -(instant_ns as int) } else { instant_ns as int };
    match parts {
        None => absolute >= (u64::MAX as int + 1) * 1_000_000_000,
        Some(parts) => {
            &&& parts.before_epoch == (instant_ns < 0)
            &&& parts.nanoseconds < 1_000_000_000
            &&& absolute == parts.seconds as int * 1_000_000_000 + parts.nanoseconds as int
        }
    }
}

pub open spec fn scan_request_rule(cursor: Option<&str>, request: ScanRequest<'_>) -> bool {
    request.cursor == cursor && request.limit == 20
}

pub open spec fn scan_empty_history_rule(values: Set<Seq<char>>, valid: bool) -> bool {
    valid && values == Set::<Seq<char>>::empty()
}

pub open spec fn scan_history_contains_rule(history: Set<Seq<char>>, value: Seq<char>, found: bool) -> bool {
    found == history.contains(value)
}

pub open spec fn scan_empty_page_rule(values: Set<Seq<char>>, valid: bool) -> bool {
    valid && values =~= Set::<Seq<char>>::empty()
}

pub open spec fn scan_pending_ids(entries: Seq<(String, ())>) -> Set<Seq<char>> {
    entries.to_set().map(|entry: (String, ())| entry.0@)
}

pub open spec fn scan_merge_history_rule(
    before: Set<Seq<char>>, accepted: Set<Seq<char>>, after: Set<Seq<char>>,
) -> bool {
    after =~= before.union(accepted)
}

pub open spec fn scan_record_history_rule(
    before: Set<Seq<char>>, value: Seq<char>, after: Set<Seq<char>>,
) -> bool {
    after =~= before.insert(value)
}

pub open spec fn scan_control_char(ch: char) -> bool {
    (ch as u32) < 32 || 127 <= (ch as u32) < 160
}

pub open spec fn scan_token_text_rule(token: &str, found: bool) -> bool {
    found == (exists|i: int| 0 <= i < token@.len() && scan_control_char(#[trigger] token@[i]))
}

pub closed spec fn admission_page<T>(cursor: AdmissionCursor<'_, T>) -> Seq<T> {
    cursor.entries@
}

pub closed spec fn admitted_entries<T>(cursor: AdmissionCursor<'_, T>) -> nat {
    cursor.completed as nat
}

pub open spec fn start_admission_rule<T>(page: Seq<T>, cursor: AdmissionCursor<'_, T>) -> bool {
    admission_page(cursor) == page && admitted_entries(cursor) == 0
}

pub open spec fn next_admission_rule<T>(cursor: &AdmissionCursor<'_, T>, entry: Option<&T>) -> bool {
    match entry {
        Some(entry) => admitted_entries(*cursor) < admission_page(*cursor).len()
            && *entry == admission_page(*cursor)[admitted_entries(*cursor) as int],
        None => admitted_entries(*cursor) >= admission_page(*cursor).len(),
    }
}

pub open spec fn record_admission_rule<T, E>(
    before: AdmissionCursor<'_, T>, outcome: Result<(), E>, after: Result<AdmissionCursor<'_, T>, E>,
) -> bool {
    match after {
        Err(error) => outcome == Err(error),
        Ok(next) => outcome == Ok(()) && admission_page(next) == admission_page(before)
            && admitted_entries(next) == admitted_entries(before) + (if admitted_entries(before) < admission_page(before).len() { 1nat } else { 0nat }),
    }
}

pub open spec fn scan_checkpoint_rule<T, E>(
    cursor: AdmissionCursor<'_, T>, incomplete: E, next: Option<String>,
    page: usize, action: Result<ScanCheckpoint, E>,
) -> bool {
    if admitted_entries(cursor) != admission_page(cursor).len() {
        action == Err(incomplete)
    } else {
        match action {
            Err(_) => false,
            Ok(ScanCheckpoint::Advance { count, cursor: token, pages }) =>
                count == admitted_entries(cursor) && next.is_some() && next->Some_0@ == token@ && pages == page,
            Ok(ScanCheckpoint::Reset { count }) => count == admitted_entries(cursor) && next.is_none(),
        }
    }
}

pub open spec fn scan_progress_invariant(progress: ScanProgress) -> bool {
    hash_set_inv(&progress.tokens) && hash_set_inv(&progress.identities)
}

pub open spec fn scan_progress_initial_rule(progress: ScanProgress) -> bool {
    &&& scan_progress_invariant(progress)
    &&& progress.cursor.is_none()
    &&& progress.pages == 0
    &&& progress.tokens.deep_view() == Set::<Seq<char>>::empty()
    &&& progress.identities.deep_view() == Set::<Seq<char>>::empty()
}

pub open spec fn scan_progress_checkpoint_rule(
    before: ScanProgress,
    checkpoint: ScanCheckpoint,
    accepted: Set<Seq<char>>,
    after: ScanProgress,
    count: usize,
) -> bool {
    match checkpoint {
        ScanCheckpoint::Advance { count: admitted, cursor, pages } => {
            &&& scan_progress_invariant(after)
            &&& count == admitted
            &&& after.cursor.is_some()
            &&& after.cursor->Some_0@ == cursor@
            &&& after.pages == pages
            &&& after.tokens.deep_view() =~= before.tokens.deep_view().insert(cursor@)
            &&& after.identities.deep_view() =~= before.identities.deep_view().union(accepted)
        }
        ScanCheckpoint::Reset { count: admitted } => {
            count == admitted && scan_progress_initial_rule(after)
        }
    }
}

pub open spec fn scan_page_rule(pages: usize, next: Option<usize>) -> bool {
    match next {
        Some(next) => pages < 4096 && next as int == pages + 1,
        None => pages >= 4096,
    }
}

pub open spec fn page_size_rule(entries: usize, allowed: bool) -> bool {
    allowed == (entries <= 20)
}

pub open spec fn token_rule(history: Set<Seq<char>>, token: Seq<char>, allowed: bool) -> bool {
    let bytes = vstd::utf8::encode_utf8(token).len();
    let has_control = exists |i: int| 0 <= i < token.len() && scan_control_char(#[trigger] token[i]);
    allowed == (1 <= bytes <= 4096 && !has_control && !history.contains(token))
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

pub open spec fn worker_registration_rule<P>(
    enabled: bool, provider: Option<P>, deployment: &str, incarnation: u128,
    registration: WorkerRegistration,
) -> bool {
    let provider_ready = !enabled || provider is Some;
    let nonblank = exists |index: int| 0 <= index < deployment@.len()
        && !(#[trigger] deployment@[index]).is_whitespace();
    let identity_ready = nonblank && incarnation != 0;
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

pub open spec fn orphan_identity_rule(
    prior: Set<Seq<char>>, current: Set<Seq<char>>, id: Seq<char>, after: Set<Seq<char>>, unique: bool,
) -> bool {
    &&& unique == !prior.union(current).contains(id)
    &&& after =~= if unique { current.insert(id) } else { current }
}

#[verifier::prophetic]
pub open spec fn orphan_page_observation_answers<'a, Row, Error, Observe>(
    entries: &'a [Row], observe: Observe,
) -> bool where Observe: Fn(&'a Row) -> Result<String, Error> {
    &&& forall |i: int| 0 <= i < entries@.len() ==>
        #[trigger] call_requires(observe, (&entries@[i],))
    &&& forall |i: int| #![trigger entries@[i]] 0 <= i < entries@.len() ==>
        exists |answer: Result<String, Error>| call_ensures(observe, (&entries@[i],), answer)
    &&& forall |i: int, first: Result<String, Error>, second: Result<String, Error>|
        #![trigger call_ensures(observe, (&entries@[i],), first),
                   call_ensures(observe, (&entries@[i],), second)]
        0 <= i < entries@.len()
        && call_ensures(observe, (&entries@[i],), first)
        && call_ensures(observe, (&entries@[i],), second) ==> first == second
}

#[verifier::prophetic]
pub open spec fn orphan_page_observations<'a, Row, Error, Observe>(
    entries: &'a [Row], observe: Observe,
) -> Seq<Result<String, Error>> where Observe: Fn(&'a Row) -> Result<String, Error> {
    Seq::new(entries@.len(), |i: int| choose |answer| call_ensures(observe, (&entries@[i],), answer))
}

pub open spec fn orphan_page_prefix_keys<Error>(
    replies: Seq<Result<String, Error>>, length: int,
) -> Set<Seq<char>> decreases if length <= 0 { 0 } else { length } {
    if length <= 0 {
        Set::empty()
    } else {
        let prior = orphan_page_prefix_keys(replies, length - 1);
        match replies[length - 1] {
            Ok(id) => prior.insert(id@),
            Err(_) => prior,
        }
    }
}

pub open spec fn orphan_page_id_available<Error>(
    replies: Seq<Result<String, Error>>, prior: Set<Seq<char>>, index: int,
) -> bool {
    replies[index] matches Ok(id) && !prior.contains(id@)
        && !orphan_page_prefix_keys(replies, index).contains(id@)
}

pub open spec fn orphan_page_prefix_clear<Error>(
    replies: Seq<Result<String, Error>>, prior: Set<Seq<char>>, length: int,
) -> bool {
    forall |index: int| 0 <= index < length ==>
        #[trigger] orphan_page_id_available(replies, prior, index)
}

pub open spec fn orphan_page_refusal_at<Error>(
    replies: Seq<Result<String, Error>>, prior: Set<Seq<char>>, index: int, repeat: Error,
) -> Option<Error> {
    match replies[index] {
        Err(error) => Some(error),
        Ok(_) => if orphan_page_id_available(replies, prior, index) { None } else { Some(repeat) },
    }
}

#[verifier::prophetic]
pub open spec fn orphan_page_rule<'a, Row, Error, Observe>(
    progress: &ScanProgress,
    entries: &'a [Row],
    next: Option<&String>,
    observe: Observe,
    refusals: (Error, Error, Error),
    result: Result<HashMap<String, ()>, Error>,
) -> bool where Observe: Fn(&'a Row) -> Result<String, Error> {
    let replies = orphan_page_observations(entries, observe);
    let prior = progress.identities.deep_view();
    let length = entries@.len() as int;
    if length > 20 {
        result == Err(refusals.0)
    } else if next matches Some(token)
        && !token_rule(progress.tokens.deep_view(), token@, true) {
        result == Err(refusals.1)
    } else {
        match result {
            Ok(identities) => hash_map_inv(&identities)
                && orphan_page_prefix_clear(replies, prior, length)
                && identities.deep_view().dom() =~= orphan_page_prefix_keys(replies, length),
            Err(error) => exists |index: int| 0 <= index < length
                && orphan_page_prefix_clear(replies, prior, index)
                && #[trigger] orphan_page_refusal_at(replies, prior, index, refusals.2) == Some(error),
        }
    }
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

pub open spec fn ledger_destination_rule(
    directory: bool, canonical: bool, absolute: bool, has_name: bool, mode: u32, allowed: bool,
) -> bool {
    allowed == (directory && canonical && absolute && has_name && mode % 512 == 448)
}

pub open spec fn ledger_request_file_rule(
    is_file: bool, mode: u32, size: u64, limit: u64, allowed: bool,
) -> bool {
    allowed == (is_file && mode % 512 == 384 && size <= limit)
}

pub open spec fn ledger_open_file_rule(before: (u64, u64), opened: (u64, u64), same: bool) -> bool {
    same == (before == opened)
}

pub open spec fn ledger_input_path_rule(absolute: bool, canonical: bool, allowed: bool) -> bool {
    allowed == (absolute && canonical)
}


pub open spec fn ledger_effects_rule(result: LedgerEffects) -> bool {
    &&& result.output_mode == 0o600
    &&& result.observation_timeout_secs == 10
    &&& result.writes[0] is Bytes
    &&& result.writes[1] is FileSync
    &&& result.writes[2] is DirectorySync
}

pub open spec fn ledger_truncate_rule(write_failed: bool, truncate: bool) -> bool {
    truncate <==> write_failed
}

pub open spec fn ledger_summary_rule<T>(
    digest: T, groups: usize, dependencies_read: u64, source_bytes: u64, result: LedgerSummary<T>,
) -> bool {
    &&& result.format@ == "runtime-ledger-authority-summary-v1"@
    &&& result.digest == digest
    &&& result.groups == groups
    &&& result.dependencies_read == dependencies_read
    &&& result.source_bytes == source_bytes
    &&& !result.apply_authority
}

} // verus!
