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

}
