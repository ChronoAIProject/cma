//! Checks between cluster observations, catalog admissions, and expiry effects.

use std::collections::{HashMap, HashSet};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("decisions_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const PAGE_SIZE: u32 = 20;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_SCAN_PAGES: usize = 4096;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const MAX_TOKEN_BYTES: usize = 4096;

#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures scan_page_rule(pages, next)))]
pub fn next_scan_page(pages: usize) -> Option<usize> {
    if pages < MAX_SCAN_PAGES {
        Some(pages + 1)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures page_size_rule(entries, allowed)))]
pub fn page_size_allowed(entries: usize) -> bool {
    entries <= PAGE_SIZE as usize
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    requires hash_set_inv(history),
    ensures token_rule(history.deep_view(), token@, allowed),
))]
pub fn continuation_allowed(history: &HashSet<String>, token: &String) -> bool {
    let text = token.as_str();
    let bytes = text.as_bytes();
    if !token_length_allowed(bytes.len()) {
        return false;
    }
    let has_control = scan_token_has_control(text);
    let replayed = scan_history_contains(history, token);
    !has_control && !replayed
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures effect_budget_rule(remaining_ns, budget_ns, refusal, result)))]
pub fn require_lease_budget<E>(
    remaining_ns: Option<u128>,
    budget_ns: u128,
    refusal: E,
) -> Result<(), E> {
    match remaining_ns {
        Some(remaining) if remaining > budget_ns => Ok(()),
        _ => Err(refusal),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ExpiryCommand<Provider> {
    Idle,
    MissingProvider,
    Claim { provider: Provider, admit_new: bool },
}

#[cfg_attr(verus_keep_ghost, verus_spec(command => ensures expiry_command_rule(enabled, provider, command)))]
pub fn expiry_command<Provider>(
    enabled: bool,
    provider: Option<Provider>,
) -> ExpiryCommand<Provider> {
    match provider {
        Some(provider) => ExpiryCommand::Claim {
            provider,
            admit_new: enabled,
        },
        None if enabled => ExpiryCommand::MissingProvider,
        None => ExpiryCommand::Idle,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures token_length_rule(bytes, allowed)))]
pub fn token_length_allowed(bytes: usize) -> bool {
    bytes != 0 && bytes <= MAX_TOKEN_BYTES
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WorkerRegistration {
    Ready,
    MissingProvider,
    InvalidIncarnation,
}

#[cfg_attr(verus_keep_ghost, verus_spec(registration =>
    ensures worker_registration_rule(enabled, provider, deployment, incarnation, registration)
))]
pub fn worker_registration<P>(
    enabled: bool,
    provider: Option<P>,
    deployment: &str,
    incarnation: u128,
) -> WorkerRegistration {
    if enabled && provider.is_none() {
        return WorkerRegistration::MissingProvider;
    }

    let nonblank = deployment.chars().any(
        #[cfg_attr(verus_keep_ghost, verus_spec(nonblank: bool => ensures nonblank == !character.is_whitespace()))]
        |character: char| !character.is_whitespace(),
    );
    if !nonblank || incarnation == 0 {
        WorkerRegistration::InvalidIncarnation
    } else {
        WorkerRegistration::Ready
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures index_batch_rule(entries, allowed)))]
pub fn index_batch_allowed(entries: usize) -> bool {
    entries != 0 && entries <= 64
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures index_name_rule(bytes, has_control, allowed)))]
pub fn index_name_allowed(bytes: usize, has_control: bool) -> bool {
    !has_control && bytes > 0 && bytes <= 128
}

#[cfg_attr(verus_keep_ghost, verus_spec(found => ensures catalog_collection_rule(collections, collection, found)))]
pub fn catalog_scope_contains(collections: &[&str], collection: &str) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= collections.len(),
            forall|i: int| 0 <= i < index ==> #[trigger] collections@[i]@ != collection@,
        decreases collections.len() - index
    ))]
    while index < collections.len() {
        if collections[index] == collection {
            return true;
        }
        index += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures catalog_action_rule(collections, collection, action, allowed)))]
pub fn catalog_action_allowed(collections: &[&str], collection: &str, action: &str) -> bool {
    if collection.is_empty() {
        action == "listCollections"
    } else {
        catalog_scope_contains(collections, collection)
            && (action == "find" || action == "listIndexes")
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(scanner => ensures orphan_scan_rule(enabled, available, scanner)))]
pub fn orphan_scan_source<Scanner>(enabled: bool, available: Option<Scanner>) -> Option<Scanner> {
    if enabled {
        available
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures backup_absence_rule(absent, refusal, result)))]
pub fn require_backup_absence<E>(absent: bool, refusal: E) -> Result<(), E> {
    if absent {
        Ok(())
    } else {
        Err(refusal)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(closed => ensures closed_index_cursor_rule(id, closed)))]
pub fn closed_index_cursor(id: i64) -> bool {
    id == 0
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures complete_index_rule(second_match, sparse, hidden, unique_valid, unknown_field, allowed)))]
pub fn complete_index_options(
    second_match: bool,
    sparse: Option<bool>,
    hidden: Option<bool>,
    unique_valid: bool,
    unknown_field: bool,
) -> bool {
    !second_match
        && sparse == Some(false)
        && hidden == Some(false)
        && unique_valid
        && !unknown_field
}

#[cfg_attr(verus_keep_ghost, verus_spec(unique =>
    requires hash_set_inv(prior), hash_map_inv(old(current)),
    ensures orphan_identity_rule(
        prior.deep_view(), old(current).deep_view().dom(), id@,
        final(current).deep_view().dom(), unique,
    ), hash_map_inv(final(current)),
))]
pub fn record_orphan_identity(
    prior: &HashSet<String>,
    current: &mut HashMap<String, ()>,
    id: &String,
) -> bool {
    if scan_history_contains(prior, id) {
        return false;
    }
    let seen_on_page = current.contains_key(id);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        reveal(obeys_deep_eq);
        assert(obeys_deep_eq::<String>());
        vstd::std_specs::hash::lemma_hash_map_contains_key_ensures_if_obeys_deep_eq(
            current, id, seen_on_page,
        );
    }
    if seen_on_page {
        return false;
    }

    let key = id.clone();
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! {
        let ghost previous = *current;
        let ghost inserted = key;
    }
    let _replaced = current.insert(key, ());
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        vstd::std_specs::hash::lemma_hash_map_insert_ensures_if_obeys_deep_eq(
            &previous, &*current, inserted, (), _replaced,
        );
        assert(current.deep_view().dom() =~= previous.deep_view().dom().insert(id@));
    }
    true
}

/// Rule — Check size, then the optional continuation, then each observation before its identity.
/// Return the first refusal or the complete set of identities in the page.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires hash_set_inv(&progress.tokens), hash_set_inv(&progress.identities),
        orphan_page_observation_answers(entries, observe),
    ensures orphan_page_rule(progress, entries, next, observe, refusals, result),
))]
pub fn validate_orphan_page<'a, Row, Error, Observe>(
    progress: &ScanProgress,
    entries: &'a [Row],
    next: Option<&String>,
    observe: Observe,
    refusals: (Error, Error, Error),
) -> Result<HashMap<String, ()>, Error>
where
    Observe: Fn(&'a Row) -> Result<String, Error>,
{
    if !page_size_allowed(entries.len()) {
        return Err(refusals.0);
    }
    if let Some(token) = next {
        if !continuation_allowed(&progress.tokens, token) {
            return Err(refusals.1);
        }
    }

    let mut identities = scan_empty_page();
    let mut index = 0;
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! {
        let ghost replies = orphan_page_observations(entries, observe);
        let ghost prior = progress.identities.deep_view();
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(orphan_page_prefix_keys(replies, 0) =~= Set::<Seq<char>>::empty());
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= entries.len(), entries.len() <= 20,
            hash_set_inv(&progress.identities), hash_map_inv(&identities),
            next matches Some(token) ==> token_rule(progress.tokens.deep_view(), token@, true),
            orphan_page_observation_answers(entries, observe),
            replies == orphan_page_observations(entries, observe),
            replies.len() == entries.len(),
            prior == progress.identities.deep_view(),
            orphan_page_prefix_clear(replies, prior, index as int),
            identities.deep_view().dom() =~= orphan_page_prefix_keys(replies, index as int),
        decreases entries.len() - index,
    ))]
    while index < entries.len() {
        let row = &entries[index];
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(row == &entries@[index as int]);
            assert(call_requires(observe, (row,)));
        }
        let answer = observe(row);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(call_ensures(observe, (row,), answer));
            assert(call_ensures(observe, (row,), replies[index as int]));
            assert(replies[index as int] == answer);
        }
        let id = match answer {
            Ok(id) => id,
            Err(error) => {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    assert(orphan_page_refusal_at(replies, prior, index as int, refusals.2)
                        == Some(error));
                    assert(exists |first: int| 0 <= first < entries@.len()
                        && orphan_page_prefix_clear(replies, prior, first)
                        && #[trigger] orphan_page_refusal_at(replies, prior, first, refusals.2)
                            == Some(error));
                }
                return Err(error);
            }
        };
        if !record_orphan_identity(&progress.identities, &mut identities, &id) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(orphan_page_refusal_at(replies, prior, index as int, refusals.2)
                    == Some(refusals.2));
                assert(exists |first: int| 0 <= first < entries@.len()
                    && orphan_page_prefix_clear(replies, prior, first)
                    && #[trigger] orphan_page_refusal_at(replies, prior, first, refusals.2)
                        == Some(refusals.2));
            }
            return Err(refusals.2);
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            let i = index as int;
            assert(orphan_page_prefix_keys(replies, i + 1) =~=
                orphan_page_prefix_keys(replies, i).insert(id@));
            assert forall |j: int| 0 <= j < i + 1 implies
                #[trigger] orphan_page_id_available(replies, prior, j) by {
                if j < i {
                    assert(orphan_page_id_available(replies, prior, j));
                }
            }
        }
        index += 1;
    }
    Ok(identities)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CatalogGrantActions {
    pub first: &'static str,
    pub second: Option<&'static str>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(actions => ensures catalog_grant_rule(collection, actions)))]
pub fn catalog_grant_actions(collection: bool) -> CatalogGrantActions {
    if collection {
        CatalogGrantActions {
            first: "find",
            second: Some("listIndexes"),
        }
    } else {
        CatalogGrantActions {
            first: "listCollections",
            second: None,
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures index_field_rule(field, allowed)))]
pub fn index_field_allowed(field: &str) -> bool {
    field == "v"
        || field == "ns"
        || field == "name"
        || field == "key"
        || field == "unique"
        || field == "sparse"
        || field == "hidden"
        || field == "background"
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct IndexList<'a> {
    pub collection: &'a str,
    pub batch_size: i32,
    pub max_time_ms: i32,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures index_list_rule(collection, plan)))]
pub fn index_list(collection: &str) -> IndexList<'_> {
    IndexList {
        collection,
        batch_size: 64,
        max_time_ms: 2000,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum IndexResponseError {
    OpenCursor(i64),
    Incomplete,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum IndexRead<'a, T> {
    Return(T),
    Refuse,
    KillAndRefuse {
        collection: &'a str,
        cursor: i64,
        max_time_ms: i32,
    },
}

#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures index_read_rule(collection, decoded, action)))]
pub fn index_read<'a, T>(
    collection: &'a str,
    decoded: Result<T, IndexResponseError>,
) -> IndexRead<'a, T> {
    match decoded {
        Ok(batch) => IndexRead::Return(batch),
        Err(IndexResponseError::Incomplete) => IndexRead::Refuse,
        Err(IndexResponseError::OpenCursor(cursor)) => IndexRead::KillAndRefuse {
            collection,
            cursor,
            max_time_ms: 2000,
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum IndexBoolean {
    Missing,
    Present(bool),
    Malformed,
}

#[cfg_attr(verus_keep_ghost, verus_spec(decoded => ensures index_boolean_rule(value, decoded)))]
pub fn decode_index_boolean(value: IndexBoolean) -> Option<bool> {
    match value {
        IndexBoolean::Missing => Some(false),
        IndexBoolean::Present(value) => Some(value),
        IndexBoolean::Malformed => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ExpiryBudget {
    pub timeout_seconds: u64,
    pub required_seconds: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ExpiryStep {
    Delete(ExpiryBudget),
    Observe(ExpiryBudget),
    RequireIndependentAbsence,
    Save(ExpiryBudget),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ExpiryPlan {
    pub claim: ExpiryBudget,
    pub steps: [ExpiryStep; 4],
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures expiry_plan_rule(plan)))]
pub fn expiry_plan() -> ExpiryPlan {
    ExpiryPlan {
        claim: ExpiryBudget {
            timeout_seconds: 5,
            required_seconds: 5,
        },
        steps: [
            ExpiryStep::Delete(ExpiryBudget {
                timeout_seconds: 20,
                required_seconds: 20 + 5,
            }),
            ExpiryStep::Observe(ExpiryBudget {
                timeout_seconds: 20,
                required_seconds: 20 + 5,
            }),
            ExpiryStep::RequireIndependentAbsence,
            ExpiryStep::Save(ExpiryBudget {
                timeout_seconds: 5,
                required_seconds: 5,
            }),
        ],
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(deadline => ensures expiry_deadline_rule(now_ns, deadline)))]
pub fn expiry_deadline(now_ns: i128) -> Option<i128> {
    now_ns.checked_add(60_000_000_000)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct EpochParts {
    pub before_epoch: bool,
    pub seconds: u64,
    pub nanoseconds: u32,
}

#[cfg_attr(verus_keep_ghost, verus_spec(parts => ensures epoch_parts_rule(instant_ns, parts)))]
pub fn epoch_parts(instant_ns: i128) -> Option<EpochParts> {
    let before_epoch = instant_ns < 0;
    let magnitude = if before_epoch {
        (-(instant_ns + 1)) as u128 + 1
    } else {
        instant_ns as u128
    };
    let seconds = magnitude / 1_000_000_000;
    if seconds > u64::MAX as u128 {
        return None;
    }
    Some(EpochParts {
        before_epoch,
        seconds: seconds as u64,
        nanoseconds: (magnitude % 1_000_000_000) as u32,
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ScanRequest<'a> {
    pub cursor: Option<&'a str>,
    pub limit: u32,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures scan_request_rule(cursor, result)))]
pub fn scan_request(cursor: Option<&str>) -> ScanRequest<'_> {
    ScanRequest {
        cursor,
        limit: PAGE_SIZE,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(history => ensures scan_empty_history_rule(history.deep_view(), hash_set_inv(&history))))]
pub fn scan_empty_history() -> HashSet<String> {
    let history = HashSet::new();
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        broadcast use vstd::std_specs::hash::group_hash_axioms;
        assert(hash_set_inv(&history));
        assert(history.deep_view() == Set::<Seq<char>>::empty());
    }
    history
}

#[cfg_attr(verus_keep_ghost, verus_spec(page =>
    ensures scan_empty_page_rule(page.deep_view().dom(), hash_map_inv(&page)),
))]
pub fn scan_empty_page() -> HashMap<String, ()> {
    let page = HashMap::new();
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        broadcast use vstd::std_specs::hash::group_hash_axioms;
        vstd::std_specs::hash::lemma_hashmap_deepview_dom(page);
        assert(hash_map_inv(&page));
        assert(page.deep_view().dom() =~= Set::<Seq<char>>::empty());
    }
    page
}

#[cfg_attr(verus_keep_ghost, verus_spec(
    requires hash_set_inv(old(history)), hash_map_inv(&accepted),
    ensures scan_merge_history_rule(
        old(history).deep_view(), accepted.deep_view().dom(), final(history).deep_view(),
    ), hash_set_inv(final(history)),
))]
pub fn scan_merge_history(history: &mut HashSet<String>, accepted: HashMap<String, ()>) {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! {
        let ghost original = history.deep_view();
        let ghost page = accepted;
    }
    history.reserve(accepted.len());
    let mut entries = accepted.into_iter();
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        broadcast use Set::lemma_map_contains;
        let remaining = vstd::std_specs::iter::IteratorSpec::remaining(&entries);
        vstd::std_specs::hash::lemma_hashmap_deepview_dom(page);
        assert(remaining.to_set() == page@.kv_pairs());
        assert forall|id: Seq<char>| #[trigger] scan_pending_ids(remaining).contains(id)
            <==> page.deep_view().dom().contains(id) by {
            if scan_pending_ids(remaining).contains(id) {
                let entry = choose |entry: (String, ())|
                    remaining.to_set().contains(entry) && entry.0@ == id;
                let key = choose |key: String|
                    page@.dom().contains(key) && entry == (key, page@[key]);
                assert(page@.dom().map(|key: String| key@).contains(id));
            }
            if page.deep_view().dom().contains(id) {
                let key = choose |key: String| page@.dom().contains(key) && id == key@;
                assert(page@.kv_pairs().contains((key, page@[key])));
                assert(remaining.to_set().contains((key, ())));
            }
        }
        assert(scan_pending_ids(remaining) =~= page.deep_view().dom());
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            hash_set_inv(&*history),
            original == old(history).deep_view(),
            page.deep_view().dom() == accepted.deep_view().dom(),
            history.deep_view().union(scan_pending_ids(
                vstd::std_specs::iter::IteratorSpec::remaining(&entries),
            )) =~= original.union(page.deep_view().dom()),
        decreases vstd::std_specs::iter::IteratorSpec::remaining(&entries).len(),
    ))]
    loop {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! {
            let ghost remaining = vstd::std_specs::iter::IteratorSpec::remaining(&entries);
            let ghost recorded = history.deep_view();
        }
        let Some((id, ())) = entries.next() else {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                broadcast use {Seq::to_set_ensures, Set::lemma_map_contains};
                assert(vstd::std_specs::iter::IteratorSpec::remaining(&entries).len() == 0);
                assert(scan_pending_ids(
                    vstd::std_specs::iter::IteratorSpec::remaining(&entries),
                ) =~= Set::<Seq<char>>::empty());
                assert(history.deep_view() =~= original.union(page.deep_view().dom()));
                assert(scan_merge_history_rule(
                    old(history).deep_view(), accepted.deep_view().dom(), history.deep_view(),
                ));
            }
            return;
        };
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! {
            let ghost value = (id, ());
        }
        scan_record_history(history, id);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            broadcast use {
                Seq::to_set_ensures,
                vstd::seq_lib::lemma_seq_concat_contains_all_elements,
                Set::lemma_map_contains,
            };
            let tail = vstd::std_specs::iter::IteratorSpec::remaining(&entries);
            let key_view = |entry: (String, ())| entry.0@;
            assert(remaining.len() > 0);
            assert(remaining.first() == value);
            assert(tail == remaining.drop_first());
            assert(remaining =~= seq![value] + tail) by {
                assert forall|i: int| 0 <= i < remaining.len()
                    implies remaining[i] == (seq![value] + tail)[i] by {
                    if i > 0 {
                        assert(tail[i - 1] == remaining[i]);
                    }
                }
            }
            assert(remaining.to_set() =~= tail.to_set().insert(value));
            tail.to_set().lemma_set_map_insert_commute(value, key_view);
            let pending = scan_pending_ids(tail);
            assert(scan_pending_ids(remaining) =~= pending.insert(value.0@));
            assert(history.deep_view().union(pending) =~= recorded.union(scan_pending_ids(remaining)));
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(found =>
    requires hash_set_inv(history),
    ensures scan_history_contains_rule(history.deep_view(), value@, found),
))]
pub fn scan_history_contains(history: &HashSet<String>, value: &String) -> bool {
    let found = history.contains(value);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        reveal(obeys_deep_eq);
        assert(obeys_deep_eq::<String>());
        lemma_hash_set_contains_ensures_if_obeys_deep_eq(history, value, found);
    }
    found
}

#[cfg_attr(verus_keep_ghost, verus_spec(
    requires hash_set_inv(old(history)),
    ensures scan_record_history_rule(old(history).deep_view(), value@, final(history).deep_view()),
        hash_set_inv(final(history)),
))]
pub fn scan_record_history(history: &mut HashSet<String>, value: String) {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! {
        let ghost previous = *history;
        let ghost key = value;
    }
    let _inserted = history.insert(value);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        reveal(obeys_deep_eq);
        assert(obeys_deep_eq::<String>());
        vstd::std_specs::hash::lemma_hash_set_insert_ensures_if_obeys_deep_eq(
            &previous, &*history, key, _inserted,
        );
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(control => ensures scan_token_text_rule(token, control)))]
pub fn scan_token_has_control(token: &str) -> bool {
    token.chars().any(
        #[cfg_attr(verus_keep_ghost, verus_spec(control: bool => ensures control == scan_control_char(ch)))]
        |ch: char| ch <= '\u{1f}' || ('\u{7f}'..='\u{9f}').contains(&ch),
    )
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct AdmissionCursor<'a, T> {
    entries: &'a [T],
    completed: usize,
}

#[cfg_attr(verus_keep_ghost, verus_spec(cursor => ensures start_admission_rule(entries@, cursor)))]
pub fn start_admission<T>(entries: &[T]) -> AdmissionCursor<'_, T> {
    AdmissionCursor {
        entries,
        completed: 0,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(entry => ensures next_admission_rule(cursor, entry)))]
pub fn next_admission<'a, T>(cursor: &AdmissionCursor<'a, T>) -> Option<&'a T> {
    if cursor.completed < cursor.entries.len() {
        Some(&cursor.entries[cursor.completed])
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures record_admission_rule(cursor, outcome, result)))]
pub fn record_admission<'a, T, E>(
    mut cursor: AdmissionCursor<'a, T>,
    outcome: Result<(), E>,
) -> Result<AdmissionCursor<'a, T>, E> {
    outcome?;
    if cursor.completed < cursor.entries.len() {
        cursor.completed += 1;
    }
    Ok(cursor)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ScanCheckpoint {
    Advance {
        count: usize,
        cursor: String,
        pages: usize,
    },
    Reset {
        count: usize,
    },
}

#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures scan_checkpoint_rule(cursor, incomplete, next, page, action)))]
pub fn scan_checkpoint<T, E>(
    cursor: AdmissionCursor<'_, T>,
    incomplete: E,
    next: Option<String>,
    page: usize,
) -> Result<ScanCheckpoint, E> {
    if cursor.completed != cursor.entries.len() {
        return Err(incomplete);
    }
    let count = cursor.completed;
    match next {
        Some(cursor) => Ok(ScanCheckpoint::Advance {
            count,
            cursor,
            pages: page,
        }),
        None => Ok(ScanCheckpoint::Reset { count }),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ScanProgress {
    pub cursor: Option<String>,
    pub tokens: HashSet<String>,
    pub identities: HashSet<String>,
    pub pages: usize,
}

#[cfg_attr(verus_keep_ghost, verus_spec(progress => ensures scan_progress_initial_rule(progress)))]
pub fn scan_start_progress() -> ScanProgress {
    ScanProgress {
        cursor: None,
        tokens: scan_empty_history(),
        identities: scan_empty_history(),
        pages: 0,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(count =>
    requires scan_progress_invariant(*old(progress)), hash_map_inv(&accepted),
    ensures scan_progress_checkpoint_rule(
        *old(progress), checkpoint, accepted.deep_view().dom(), *final(progress), count,
    ),
))]
pub fn apply_scan_checkpoint(
    progress: &mut ScanProgress,
    checkpoint: ScanCheckpoint,
    accepted: HashMap<String, ()>,
) -> usize {
    match checkpoint {
        ScanCheckpoint::Advance {
            count,
            cursor,
            pages,
        } => {
            scan_record_history(&mut progress.tokens, cursor.clone());
            scan_merge_history(&mut progress.identities, accepted);
            progress.pages = pages;
            progress.cursor = Some(cursor);
            count
        }
        ScanCheckpoint::Reset { count } => {
            *progress = scan_start_progress();
            count
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures ledger_destination_rule(private_directory, canonical_parent, absolute, has_name, mode, allowed)))]
pub fn ledger_destination_allowed(
    private_directory: bool,
    canonical_parent: bool,
    absolute: bool,
    has_name: bool,
    mode: u32,
) -> bool {
    private_directory && canonical_parent && absolute && has_name && mode % 512 == 448
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures ledger_request_file_rule(is_file, mode, size, limit, allowed)))]
pub fn ledger_request_file_allowed(is_file: bool, mode: u32, size: u64, limit: u64) -> bool {
    is_file && mode % 512 == 384 && size <= limit
}

#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures ledger_open_file_rule(before, opened, same)))]
pub fn ledger_same_open_file(before: (u64, u64), opened: (u64, u64)) -> bool {
    before.0 == opened.0 && before.1 == opened.1
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures ledger_input_path_rule(absolute, canonical, allowed)))]
pub fn ledger_input_path_allowed(absolute: bool, canonical: bool) -> bool {
    absolute && canonical
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum LedgerWrite {
    Bytes,
    FileSync,
    DirectorySync,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LedgerEffects {
    pub output_mode: u32,
    pub observation_timeout_secs: u64,
    pub writes: [LedgerWrite; 3],
}

/// Create private output, then make the bytes and their directory entry durable in that order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ledger_effects_rule(result)))]
pub fn ledger_effects() -> LedgerEffects {
    LedgerEffects {
        output_mode: 0o600,
        observation_timeout_secs: 10,
        writes: [LedgerWrite::Bytes, LedgerWrite::FileSync, LedgerWrite::DirectorySync],
    }
}

/// A failed write or synchronization requires removal of the incomplete bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ledger_truncate_rule(write_failed, result)))]
pub fn ledger_truncate(write_failed: bool) -> bool {
    write_failed
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LedgerSummary<T> {
    pub format: &'static str,
    pub digest: T,
    pub groups: usize,
    pub dependencies_read: u64,
    pub source_bytes: u64,
    pub apply_authority: bool,
}

/// The summary identifies the bytes just written and grants no apply authority.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures ledger_summary_rule(digest, groups, dependencies_read, source_bytes, result)
))]
pub fn ledger_summary<T>(
    digest: T,
    groups: usize,
    dependencies_read: u64,
    source_bytes: u64,
) -> LedgerSummary<T> {
    LedgerSummary {
        format: "runtime-ledger-authority-summary-v1",
        digest,
        groups,
        dependencies_read,
        source_bytes,
        apply_authority: false,
    }
}
