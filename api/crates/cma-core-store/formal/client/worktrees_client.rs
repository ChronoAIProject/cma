use cma_core_store::worktrees::rules::{
    page_read_limit, permits_create, permits_save, textual_mirrors_match, WorktreeMirrors,
};
use vstd::prelude::*;

verus! {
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
}
