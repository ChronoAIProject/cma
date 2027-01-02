verus! {

pub open spec fn worktree_retained_identity_rule(field: &str) -> bool {
    field@ == "_id"@
}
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

    pub open spec fn worktree_metadata_mirrors(
        stored_status: Option<&str>, status: &str,
        stored_revision: Option<i64>, revision: i64, matches: bool,
    ) -> bool {
        matches <==> text_matches(stored_status, status) && stored_revision == Some(revision)
    }

    pub open spec fn worktree_cas_acknowledgment(matched_count: u64, matched: bool) -> bool {
        matched <==> matched_count == 1
    }

    pub open spec fn worktree_cas_miss<E>(
        retained: Option<Result<(), E>>, miss: Result<WorktreeMiss, E>,
    ) -> bool {
        &&& (retained.is_none() ==> miss == Ok(WorktreeMiss::Missing))
        &&& (retained == Some(Ok(())) ==> miss == Ok(WorktreeMiss::Conflict))
        &&& (retained.is_some() && retained.unwrap().is_err()
            ==> miss == Err(retained.unwrap().unwrap_err()))
    }

    pub open spec fn worktree_page_continuation<T>(
        read: Seq<T>, requested: u16, delivered: Seq<T>, cursor_index: Option<usize>,
    ) -> bool {
        &&& delivered =~= read.take(
            if read.len() > requested { read.len() as int - 1 } else { read.len() as int },
        )
        &&& (cursor_index.is_some() <==> read.len() > requested && delivered.len() > 0)
        &&& (cursor_index.is_some() ==> cursor_index.unwrap() as int + 1 == delivered.len())
    }

    pub open spec fn worktree_record_mirrors(
        stored: WorktreeMirrors<Option<&str>>, value: WorktreeMirrors<&str>,
        stored_state: WorktreeState<Option<&str>, Option<i64>>, state: WorktreeState<&str, i64>, matches: bool,
    ) -> bool {
        matches == (worktree_textual_mirrors(stored, value, true)
            && text_matches(stored_state.status, state.status) && stored_state.revision == Some(state.revision))
    }

    pub open spec fn worktree_lookup_rule(id: &str, lookup: WorktreeLookup<'_>) -> bool {
        lookup.field@ == "_id"@ && lookup.id@ == id@
    }
}
