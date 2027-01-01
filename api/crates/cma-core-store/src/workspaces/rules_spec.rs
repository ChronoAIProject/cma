verus! {

pub open spec fn holds_text(stored: Option<&str>, value: &str) -> bool {
    stored matches Some(text) && text@ == value@
}

pub open spec fn name_release_rule(
    removed_at: Option<&str>, status: WorkspaceStatus, failure: Option<&str>, discarded: &str,
    work_ready_at: &str, release: Option<&str>,
) -> bool {
    &&& (removed_at is Some ==> release == removed_at)
    &&& (removed_at is None && status is Failed && holds_text(failure, discarded) ==> release == Some(work_ready_at))
    &&& (removed_at is None && !(status is Failed && holds_text(failure, discarded)) ==> release is None)
}

pub open spec fn origin_name_rule(origin: OriginKind, name: &str) -> bool {
    &&& (origin is Manual ==> name@ == "manual"@)
    &&& (origin is Profile ==> name@ == "sandbox_profile"@)
    &&& (origin is Trigger ==> name@ == "trigger"@)
    &&& (origin is Lifecycle ==> name@ == "lifecycle"@)
}

pub open spec fn workspace_texts_rule(
    stored: WorkspaceTexts<Option<&str>>, value: WorkspaceTexts<&str>, agrees: bool,
) -> bool {
    agrees <==> {
        &&& holds_text(stored.id, value.id)
        &&& holds_text(stored.sandbox, value.sandbox)
        &&& holds_text(stored.owner, value.owner)
        &&& holds_text(stored.name, value.name)
        &&& holds_text(stored.origin, value.origin)
        &&& holds_text(stored.status, value.status)
        &&& holds_text(stored.ready_at, value.ready_at)
    }
}

pub open spec fn optional_text_rule(
    stored: StoredColumn<&str>, value: Option<&str>, may_be_absent: bool, agrees: bool,
) -> bool {
    agrees <==> match value {
        Some(text) => stored matches StoredColumn::Value(column) && column@ == text@,
        None => stored is Null || (stored is Absent && may_be_absent),
    }
}

pub open spec fn origin_index_rule(stored: StoredColumn<i64>, value: Option<u16>, agrees: bool) -> bool {
    agrees <==> match value {
        Some(index) => stored matches StoredColumn::Value(column) && column as int == index as int,
        None => stored is Null,
    }
}

pub open spec fn workspace_shard_rule(stored: StoredColumn<i64>, shard: u16, agrees: bool) -> bool {
    agrees <==> stored is Absent || (stored matches StoredColumn::Value(column) && column as int == shard as int)
}

pub open spec fn workspace_counters_rule(
    stored: WorkspaceCounters<Option<i64>, Option<bool>>, value: WorkspaceCounters<i64, bool>, agrees: bool,
) -> bool {
    agrees <==> {
        &&& stored.next_worktree == Some(value.next_worktree)
        &&& stored.revision == Some(value.revision)
        &&& stored.pending == Some(value.pending)
    }
}

pub open spec fn save_is_current(save: WorkspaceSave<'_>) -> bool {
    &&& save.stored_revision == save.expected
    &&& save.execution_kept
    &&& save.revision as int == save.expected as int + 1
    &&& (save.status is Ready ==> save.owner@ == save.stored_owner@ && save.sandbox@ == save.stored_sandbox@)
}

pub open spec fn first_ready(save: WorkspaceSave<'_>) -> bool {
    save.status is Ready && !(save.stored_status is Ready)
}

pub open spec fn save_route_rule(save: WorkspaceSave<'_>, route: SaveRoute<'_>) -> bool {
    &&& (route is Conflict <==> !save_is_current(save))
    &&& (route is ReadyTimeMissing <==> save_is_current(save) && first_ready(save) && save.ready_at is None)
    &&& (route is CommitMissing <==> save_is_current(save) && first_ready(save) && save.ready_at is Some && save.resolved_commit is None)
    &&& (route matches SaveRoute::AppendReady { event_at, resolved_commit } ==> save.ready_at == Some(event_at) && save.resolved_commit == Some(resolved_commit))
    &&& (route is Publish <==> save_is_current(save) && !first_ready(save) && save.authority)
    &&& (route is Replace <==> save_is_current(save) && !first_ready(save) && !save.authority)
}

/// A stored value or an array of values. Equal numbers stand for equal BSON values.
pub enum StoredCell {
    One(int),
    Many(Set<int>),
}

pub struct StoredCandidate {
    pub cell: spec_fn(CandidateField) -> StoredCell,
    pub fields: Set<Seq<char>>,
}

pub open spec fn cell_matches(cell: StoredCell, value: int) -> bool {
    match cell {
        StoredCell::One(stored) => stored == value,
        StoredCell::Many(stored) => stored.contains(value),
    }
}

pub open spec fn cell_in(cell: StoredCell, scope: Set<int>) -> bool {
    match cell {
        StoredCell::One(stored) => scope.contains(stored),
        StoredCell::Many(stored) => !stored.disjoint(scope),
    }
}

pub open spec fn candidate_selected(
    plan: CandidatePlan, row: StoredCandidate, observed: spec_fn(CandidateField) -> int, scope: Set<int>,
) -> bool {
    &&& cell_matches((row.cell)(plan.matched@[0]), observed(plan.matched@[0]))
    &&& cell_matches((row.cell)(plan.matched@[1]), observed(plan.matched@[1]))
    &&& cell_matches((row.cell)(plan.matched@[2]), observed(plan.matched@[2]))
    &&& cell_matches((row.cell)(plan.matched@[3]), observed(plan.matched@[3]))
    &&& cell_matches((row.cell)(plan.matched@[4]), observed(plan.matched@[4]))
    &&& cell_matches((row.cell)(plan.matched@[5]), observed(plan.matched@[5]))
    &&& cell_matches((row.cell)(plan.matched@[6]), observed(plan.matched@[6]))
    &&& cell_in((row.cell)(plan.in_scope), scope)
    &&& !row.fields.contains(plan.absent@[0]@) && !row.fields.contains(plan.absent@[1]@)
    &&& (row.cell)(plan.exact@[0]) == StoredCell::One(observed(plan.exact@[0]))
    &&& (row.cell)(plan.exact@[1]) == StoredCell::One(observed(plan.exact@[1]))
    &&& (row.cell)(plan.exact@[2]) == StoredCell::One(observed(plan.exact@[2]))
    &&& (row.cell)(plan.exact@[3]) == StoredCell::One(observed(plan.exact@[3]))
    &&& (row.cell)(plan.exact@[4]) == StoredCell::One(observed(plan.exact@[4]))
    &&& (row.cell)(plan.exact@[5]) == StoredCell::One(observed(plan.exact@[5]))
}

pub open spec fn candidate_is(row: StoredCandidate, field: CandidateField, observed: spec_fn(CandidateField) -> int) -> bool {
    (row.cell)(field) == StoredCell::One(observed(field))
}

/// The observed row of this scope, with both copies of its Sandbox, owner and revision, its work and no cleanup.
pub open spec fn candidate_rule(plan: CandidatePlan) -> bool {
    forall |row: StoredCandidate, observed: spec_fn(CandidateField) -> int, scope: Set<int>|
        #[trigger] candidate_selected(plan, row, observed, scope) <==> {
            &&& candidate_is(row, CandidateField::Shard, observed) && scope.contains(observed(CandidateField::Shard))
            &&& candidate_is(row, CandidateField::Sandbox, observed) && candidate_is(row, CandidateField::RecordSandbox, observed)
            &&& candidate_is(row, CandidateField::RecordOwner, observed) && candidate_is(row, CandidateField::RecordRevision, observed)
            &&& candidate_is(row, CandidateField::RecordWork, observed)
            &&& cell_matches((row.cell)(CandidateField::Id), observed(CandidateField::Id))
            &&& cell_matches((row.cell)(CandidateField::Version), observed(CandidateField::Version))
            &&& cell_matches((row.cell)(CandidateField::Owner), observed(CandidateField::Owner))
            &&& cell_matches((row.cell)(CandidateField::Revision), observed(CandidateField::Revision))
            &&& cell_matches((row.cell)(CandidateField::Status), observed(CandidateField::Status))
            &&& !row.fields.contains("channel_reuse_cleanup_execution"@)
            &&& !row.fields.contains("owned_workspace_cleanup_admission_v1"@)
        }
}

pub open spec fn workspace_row_rule(columns: WorkspaceRowColumns, agrees: bool) -> bool {
    agrees <==> {
        &&& columns.texts
        &&& columns.shard
        &&& columns.origin_index
        &&& columns.origin_launch
        &&& columns.origin_operation
        &&& columns.removed_at
        &&& columns.lease_expiry
        &&& columns.counters
    }
}

}
