use cma_core_store::worktrees::rules::{
    cas_matched_one, classify_unmatched_write, finish_page, metadata_mirrors_match, page_read_limit,
    permits_create, permits_save, record_mirrors_match, textual_mirrors_match, worktree_lookup,
    worktree_retained_identity, WorktreeMirrors, WorktreeMiss, WorktreeState,
};
use vstd::prelude::*;

verus! {
    pub fn replacement_keeps_the_worktree_identity() {
        let field = worktree_retained_identity();
        proof { reveal_strlit("_id"); }
        assert(field@ == "_id"@); // checks worktree_retained_identity_rule with worktrees_client::replacement_keeps_the_worktree_identity in worktrees::worktree_bson_mirrors_preserve_identity_and_types
    }

    pub fn check_initial_revision(revision: u64) {
        let allowed = permits_create(revision);
        assert(allowed ==> revision == 1);
        let first = permits_create(1);
        let later = permits_create(2);
        assert(first && !later); // checks worktree_initial_revision with worktrees_client::check_initial_revision in worktrees::worktree_revision_bounds
    }

    pub fn check_next_revision(expected: u64, revision: u64) {
        let allowed = permits_save(expected, revision);
        assert(allowed ==> revision > expected && revision as int == expected as int + 1);
        let next = permits_save(8, 9);
        let skipped = permits_save(8, 10);
        let overflow = permits_save(u64::MAX, 0);
        assert(next && !skipped && !overflow); // checks worktree_next_revision with worktrees_client::check_next_revision in worktrees::worktree_revision_bounds
    }

    pub fn check_page_read_limit(requested: u16, maximum: u16) {
        let limit = page_read_limit(requested, maximum);
        assert(limit.is_some() ==> requested > 0 && requested <= maximum);
        let first = page_read_limit(1, 200);
        let last = page_read_limit(200, 200);
        let zero = page_read_limit(0, 200);
        let oversized = page_read_limit(201, 200);
        assert(first == Some(2) && last == Some(201) && zero.is_none() && oversized.is_none()); // checks worktree_page_lookahead with worktrees_client::check_page_read_limit in worktrees::worktree_page_bounds
    }

    pub fn check_textual_mirrors() {
        let value = WorktreeMirrors {
            id: "tree", workspace: "workspace", sandbox: "sandbox", owner: "owner", name: "wt-1",
        };
        let exact = WorktreeMirrors {
            id: Some("tree"), workspace: Some("workspace"), sandbox: Some("sandbox"),
            owner: Some("owner"), name: Some("wt-1"),
        };
        let foreign = WorktreeMirrors { owner: Some("other"), ..exact };
        let incomplete = WorktreeMirrors { sandbox: None, ..exact };
        let matches = textual_mirrors_match(exact, value);
        let wrong_owner = textual_mirrors_match(foreign, value);
        let missing = textual_mirrors_match(incomplete, value);
        assert(matches && !wrong_owner && !missing); // checks worktree_textual_mirrors with worktrees_client::check_textual_mirrors in worktrees::worktree_bson_mirrors_preserve_identity_and_types
    }

    pub fn check_metadata_mirrors(status: &str, revision: i64) {
        let missing_revision = metadata_mirrors_match(Some(status), status, None, revision);
        assert(!missing_revision);
        let exact = metadata_mirrors_match(Some("ready"), "ready", Some(8), 8);
        let changed = metadata_mirrors_match(Some("ready"), "ready", Some(9), 8);
        let wrong_status = metadata_mirrors_match(Some("failed"), "ready", Some(8), 8);
        assert(exact && !changed && !wrong_status); // checks worktree_metadata_mirrors with worktrees_client::check_metadata_mirrors in worktrees::worktree_bson_mirrors_preserve_identity_and_types
    }

    pub fn check_cas_acknowledgment(count: u64) {
        let matched = cas_matched_one(count);
        assert(matched ==> 0 < count < 2);
        let none = cas_matched_one(0);
        let one = cas_matched_one(1);
        let several = cas_matched_one(2);
        assert(!none && one && !several); // checks worktree_cas_acknowledgment with worktrees_client::check_cas_acknowledgment in worktrees::worktree_cas_preserves_exact_acknowledgment_and_miss
    }

    pub fn check_cas_miss(error: u8) {
        let invalid = classify_unmatched_write(Some(Err(error)));
        assert(invalid == Err(error));
        let absent = classify_unmatched_write::<u8>(None);
        let current = classify_unmatched_write::<u8>(Some(Ok(())));
        assert(absent == Ok(WorktreeMiss::Missing) && current == Ok(WorktreeMiss::Conflict)); // checks worktree_cas_miss with worktrees_client::check_cas_miss in worktrees::worktree_cas_preserves_exact_acknowledgment_and_miss
    }

    pub fn check_page_continuation(rows: Vec<u8>, requested: u16) {
        let ghost before = rows@;
        let (delivered, _) = finish_page(rows, requested);
        assert(delivered@.len() <= before.len());
        assert(forall|index: int| 0 <= index < delivered@.len()
            ==> #[trigger] delivered@[index] == before[index]);
        let mut rows = Vec::new();
        rows.push(11u8);
        rows.push(22u8);
        rows.push(33u8);
        let (delivered, next) = finish_page(rows, 2);
        assert(delivered@ == seq![11u8, 22u8]);
        let mut complete = Vec::new();
        complete.push(11u8);
        let (complete, no_next) = finish_page(complete, 2);
        assert(complete@ == seq![11u8]);
        assert(next == Some(1usize) && no_next.is_none()); // checks worktree_page_continuation with worktrees_client::check_page_continuation in worktrees::worktree_continuation_uses_the_last_delivered_row
    }

    pub fn check_record_mirrors() {
        proof! { reveal_strlit("owner"); reveal_strlit("other"); reveal_strlit("ready"); reveal_strlit("deleted"); }
        let value = WorktreeMirrors {
            id: "tree", workspace: "workspace", sandbox: "sandbox", owner: "owner", name: "wt-1",
        };
        let stored = WorktreeMirrors {
            id: Some("tree"), workspace: Some("workspace"), sandbox: Some("sandbox"),
            owner: Some("owner"), name: Some("wt-1"),
        };
        let state = WorktreeState { status: "ready", revision: 4i64 };
        let stored_state = WorktreeState { status: Some("ready"), revision: Some(4i64) };
        let exact = record_mirrors_match(stored, value, stored_state, state);
        assert(exact); // checks worktree_record_mirrors with worktrees_client::check_record_mirrors in worktrees::either_mirror_mismatch_refuses_the_aggregate
        let foreign = record_mirrors_match(WorktreeMirrors { owner: Some("other"), ..stored }, value, stored_state, state);
        let status = record_mirrors_match(stored, value, WorktreeState { status: Some("deleted"), ..stored_state }, state);
        let revision = record_mirrors_match(stored, value, WorktreeState { revision: None, ..stored_state }, state);
        assert(!foreign && !status && !revision);
    }

    pub fn check_worktree_lookup(id: &str) {
        let lookup = worktree_lookup(id);
        assert(lookup.field@ == "_id"@ && lookup.id@ == id@); // checks worktree_lookup_rule with worktrees_client::check_worktree_lookup in worktrees::worktree_lookup_names_only_the_requested_identity
    }
}
