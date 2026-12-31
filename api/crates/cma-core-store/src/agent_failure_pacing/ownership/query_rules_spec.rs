verus! {

pub open spec fn hint_event_level_rule(event: &str, level: EventLevel) -> bool {
    level is Warn <==> event@ == "unavailable"@
}

pub open spec fn text_column(field: HoldText) -> (Seq<char>, Seq<char>) {
    match field {
        HoldText::Owner => ("owner"@, "$record.owner"@),
        HoldText::Sandbox => ("sandbox"@, "$record.sandbox_id"@),
        HoldText::Workspace => ("workspace"@, "$record.workspace_id"@),
        HoldText::Worktree => ("worktree"@, "$record.worktree_id"@),
        HoldText::Conversation => ("conversation"@, "$record.conversation.conversation_id"@),
        HoldText::ReadyAt => ("ready_at"@, "$record.work.ready_at"@),
        HoldText::RuntimeId => ("runtime_id"@, "$_ownership_retry_parent.record.runtime.runtime_id"@),
        HoldText::RuntimeVersion => ("runtime_version"@, "$_ownership_retry_parent.record.runtime.runtime_version"@),
        HoldText::BoundAt => ("bound_at"@, "$_ownership_retry_parent.record.runtime.bound_at"@),
    }
}

pub open spec fn compares_text(columns: Seq<TextColumn>, field: HoldText) -> bool {
    exists |i: int| 0 <= i < columns.len() && (#[trigger] columns[i]).field == field
}

pub open spec fn hold_texts_rule(columns: [TextColumn; 9]) -> bool {
    &&& forall |field: HoldText| #[trigger] compares_text(columns@, field)
    &&& forall |i: int| 0 <= i < columns@.len()
        ==> ((#[trigger] columns@[i]).key@, columns@[i].stored@) == text_column(columns@[i].field)
}

pub open spec fn number_column(field: HoldNumber) -> (Seq<char>, Seq<char>) {
    match field {
        HoldNumber::Generation => ("generation"@, "$record.conversation.runtime_generation"@),
        HoldNumber::Attempts => ("attempts"@, "$record.work.attempts"@),
        HoldNumber::CommandGeneration => ("command_generation"@, "$agent_command_admission_fence"@),
        HoldNumber::HighWater =>
            ("high_water"@, "$_ownership_retry_parent.record.lifecycle.runtime_generation_high_water"@),
    }
}

pub open spec fn compares_number(columns: Seq<NumberColumn>, field: HoldNumber) -> bool {
    exists |i: int| 0 <= i < columns.len() && (#[trigger] columns[i]).field == field
}

pub open spec fn number_kept(column: NumberColumn, numbers: &crate::agent_failure_pacing::ownership::rules::HoldNumbers) -> bool {
    let number = match column.field {
        HoldNumber::Generation => numbers.generation,
        HoldNumber::Attempts => numbers.attempts,
        HoldNumber::CommandGeneration => numbers.command_generation,
        HoldNumber::HighWater => numbers.high_water,
    };
    column.from <= number <= column.to
}

pub open spec fn numbers_kept(columns: Seq<NumberColumn>, numbers: &crate::agent_failure_pacing::ownership::rules::HoldNumbers) -> bool {
    forall |i: int| 0 <= i < columns.len() ==> #[trigger] number_kept(columns[i], numbers)
}

pub open spec fn number_column_rule(column: NumberColumn) -> bool {
    &&& (column.key@, column.stored@) == number_column(column.field)
    &&& column.from == if column.field is Generation { 1int } else { 0int }
    &&& column.to == if column.field is Attempts { 0xffff_ffffint } else { i64::MAX as int }
    &&& column.missing_is_zero <==> column.field is CommandGeneration || column.field is HighWater
    &&& column.long_only <==> column.field is CommandGeneration
}

// Together the four ranges are those that the reader requires of a stored key.
pub open spec fn hold_numbers_rule(columns: [NumberColumn; 4]) -> bool {
    &&& forall |field: HoldNumber| #[trigger] compares_number(columns@, field)
    &&& forall |i: int| 0 <= i < columns@.len() ==> number_column_rule(#[trigger] columns@[i])
    &&& forall |texts: &[usize], numbers: &crate::agent_failure_pacing::ownership::rules::HoldNumbers| texts@.len() == 0 && numbers.provision_generation is None ==>
        (#[trigger] crate::agent_failure_pacing::ownership::rules::hold_key_valid_rule(texts, None, numbers, true) <==> numbers_kept(columns@, numbers))
}

pub open spec fn hold_optional_rule(columns: OptionalColumns) -> bool {
    &&& columns.boot@ == "boot_id"@ && columns.provision@ == "provision_generation"@
    &&& columns.missing_is_null
    &&& columns.provision_from == 1
}

pub open spec fn same_columns(pair: EqualColumns, parent: Seq<char>, other: Seq<char>) -> bool {
    pair.parent@ == parent && pair.other@ == other
}

pub open spec fn parent_join_rule(join: ParentJoin) -> bool {
    &&& same_columns(join.record_id, "$_ownership_retry_parent.record.id"@, "$record.sandbox_id"@)
    &&& same_columns(join.record_owner, "$_ownership_retry_parent.record.owner"@, "$record.owner"@)
    &&& same_columns(join.row_id, "$_ownership_retry_parent._id"@, "$record.sandbox_id"@)
    &&& same_columns(join.row_owner, "$_ownership_retry_parent.owner"@, "$record.owner"@)
    &&& same_columns(join.revisions, "$_ownership_retry_parent.revision"@, "$_ownership_retry_parent.record.revision"@)
    &&& join.revision_from == 1
    &&& join.agent_absent@[0]@ == "requested_stop_reason"@ && join.agent_absent@[1]@ == "deleted_at"@
}

pub open spec fn lifecycle_name_rule(work: LifecycleWork, name: &str) -> bool {
    name@ == match work {
        LifecycleWork::CheckpointCapture => "checkpoint_capture"@,
        LifecycleWork::RuntimeUpdate => "runtime_update"@,
        LifecycleWork::RuntimeProvision => "runtime_provision"@,
        LifecycleWork::SuspendedRuntime => "suspended_runtime"@,
        LifecycleWork::HomeRecovery => "home_recovery"@,
        LifecycleWork::UnpublishedRecovery => "unpublished_recovery"@,
    }
}

pub open spec fn lifecycle_present(sandbox: &crate::agent_failure_pacing::ownership::rules::HoldSandbox, work: LifecycleWork) -> bool {
    match work {
        LifecycleWork::CheckpointCapture => sandbox.checkpoint_capture,
        LifecycleWork::RuntimeUpdate => sandbox.runtime_update,
        LifecycleWork::RuntimeProvision => sandbox.runtime_provision,
        LifecycleWork::SuspendedRuntime => sandbox.suspended_runtime,
        LifecycleWork::HomeRecovery => sandbox.home_recovery,
        LifecycleWork::UnpublishedRecovery => sandbox.unpublished_recovery,
    }
}

pub open spec fn parent_is_quiet(parent: QuietParent, sandbox: &crate::agent_failure_pacing::ownership::rules::HoldSandbox) -> bool {
    &&& sandbox.status == parent.status
    &&& forall |work: LifecycleWork| parent.absent@.contains(work) ==> !#[trigger] lifecycle_present(sandbox, work)
    &&& parent.archive_settled ==> !sandbox.archive_pending
}

// The lifecycle conditions are those of the reader's own hold decision.
pub open spec fn quiet_parent_rule(parent: QuietParent) -> bool {
    forall |sandbox: &crate::agent_failure_pacing::ownership::rules::HoldSandbox| #[trigger] parent_is_quiet(parent, sandbox) <==> {
        &&& sandbox.status is Active && !sandbox.archive_pending
        &&& !sandbox.checkpoint_capture && !sandbox.runtime_update && !sandbox.runtime_provision
        &&& !sandbox.suspended_runtime && !sandbox.home_recovery && !sandbox.unpublished_recovery
    }
}

}
