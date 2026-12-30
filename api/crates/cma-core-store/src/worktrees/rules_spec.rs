verus! {
    pub open spec fn worktree_initial_revision(revision: u64, allowed: bool) -> bool {
        allowed <==> revision as int == 1
    }

    pub open spec fn worktree_next_revision(expected: u64, revision: u64, allowed: bool) -> bool {
        allowed <==> revision as int - expected as int == 1
    }

    pub open spec fn worktree_page_lookahead(requested: u16, maximum: u16, limit: Option<i64>) -> bool {
        &&& limit.is_some() <==> 1 <= requested <= maximum
        &&& limit.is_some() ==> limit.unwrap() as int - requested as int == 1
    }

    pub open spec fn text_matches(stored: Option<&str>, value: &str) -> bool {
        match stored {
            Some(text) => text@ == value@,
            None => false,
        }
    }

    pub open spec fn worktree_textual_mirrors(
        stored: WorktreeMirrors<Option<&str>>, value: WorktreeMirrors<&str>, matches: bool,
    ) -> bool {
        matches <==> {
            &&& text_matches(stored.id, value.id)
            &&& text_matches(stored.workspace, value.workspace)
            &&& text_matches(stored.sandbox, value.sandbox)
            &&& text_matches(stored.owner, value.owner)
            &&& text_matches(stored.name, value.name)
        }
    }
}
