verus! {

pub open spec fn pending_binding_query_rule(
    records: PendingBindingRecords, after: Option<&str>, limit: u16,
    result: Result<PendingBindingQuery<'_>, &'static str>,
) -> bool {
    match result {
        Err(reason) => (limit == 0 || limit > 200)
            && reason@ == "binding page limit must be between 1 and 200"@,
        Ok(query) => {
            &&& 1 <= limit <= 200
            &&& query.limit as int == limit as int
            &&& query.pending.0@ == "pending"@ && query.pending.1
            &&& query.sort.0@ == "_id"@ && query.sort.1 == 1
            &&& (match (query.cursor, after) {
                (None, None) => true,
                (Some(cursor), Some(id)) =>
                    cursor.0@ == "_id"@ && cursor.1.0@ == "$gt"@ && cursor.1.1@ == id@,
                _ => false,
            })
            &&& (match (records, query.recoverable) {
                (PendingBindingRecords::Conversations, None) => true,
                (PendingBindingRecords::Bindings, Some(failed)) => {
                    &&& failed.disjunction@ == "$or"@
                    &&& failed.state.0@ == "record.state.status"@ && failed.state.1@ == "failed"@
                    &&& failed.work.0@ == "record.work"@ && failed.work.1@ == "idle"@
                    &&& failed.previous.0@ == "record.previous"@
                    &&& failed.existing_agent.0@ == "record.existing_agent"@
                    &&& failed.environment.0@ == "record.profile.environment"@
                    &&& failed.environment.1.0@ == "$ne"@
                },
                _ => false,
            })
        },
    }
}

pub open spec fn preparation_parent_write_rule<Schema>(
    id: &str, revision: u64, schema: Schema,
    result: Option<PreparationParentWrite<'_, Schema>>,
) -> bool {
    match result {
        None => revision > i64::MAX as u64,
        Some(write) => {
            &&& write.id.0@ == "_id"@ && write.id.1@ == id@
            &&& write.revision.0@ == "revision"@ && write.revision.1 as int == revision as int
            &&& write.schema.0@ == "document_schema_version"@ && write.schema.1 == schema
            &&& write.channel_cleanup.0@ == "channel_reuse_cleanup_execution"@
            &&& write.workspace_cleanup.0@ == "owned_workspace_cleanup_admission_v1"@
            &&& write.channel_cleanup.1.0@ == "$exists"@ && !write.channel_cleanup.1.1
            &&& write.workspace_cleanup.1.0@ == "$exists"@ && !write.workspace_cleanup.1.1
            &&& write.increment.0@ == "$inc"@ && write.increment.1.0@ == "binding_preparation_fence"@
            &&& write.increment.1.1 == 1
        },
    }
}

pub open spec fn conversation_save_bson_rule(
    binding: &str, generation: u64, conversation: &str, expected: Option<u64>, schema: i64,
    result: ConversationSave<'_>,
) -> bool {
    &&& result.key.0@ == "_id"@
    &&& result.key.1.binding@ == binding@
    &&& result.key.1.generation == generation
    &&& result.key.1.conversation@ == conversation@
    &&& result.schema.0@ == "document_schema_version"@ && result.schema.1 == schema
    &&& (match (expected, result.action) {
        (None, ConversationWriteAction::Insert) => true,
        (Some(revision), ConversationWriteAction::RevisionOutOfRange) => revision > i64::MAX as u64,
        (Some(revision), ConversationWriteAction::Replace(field)) =>
            field.0@ == "revision"@ && field.1 as int == revision as int,
        _ => false,
    })
}

pub open spec fn binding_save_bson_rule(
    id: &str, expected: Option<u64>, prior: Option<&str>, current: &str, schema: i64,
    result: BindingSave<'_>,
) -> bool {
    &&& result.id.0@ == "_id"@ && result.id.1@ == id@
    &&& result.schema.0@ == "document_schema_version"@ && result.schema.1 == schema
    &&& (match (expected, result.action) {
        (None, BindingSaveAction::Insert(history)) =>
            history.0@ == "key_history"@ && history.1@[0]@ == current@,
        (Some(revision), BindingSaveAction::Update(update)) => {
            &&& update.revision.0@ == "revision"@ && update.revision.1 as int == revision as int
            &&& update.set@ == "$set"@
            &&& update.history.0@ == "$addToSet"@
            &&& update.history.1.0@ == "key_history"@
            &&& update.history.1.1.0@ == "$each"@
            &&& (prior matches Some(old) && update.history.1.1.1@[0]@ == old@)
            &&& update.history.1.1.1@[1]@ == current@
        },
        (Some(revision), BindingSaveAction::Conflict) => revision <= i64::MAX as u64 && prior is None,
        (Some(revision), BindingSaveAction::RevisionOutOfRange) => revision > i64::MAX as u64,
        _ => false,
    })
}

pub open spec fn command_binding_lookup_rule(
    authority: Seq<u8>, result: Option<CommandBindingLookup>,
) -> bool {
    match result {
        Some(found) => found.key@ == "_id"@
            && super::binding_fence_rules::binding_authority_start_rule(authority, Some(found.start)),
        None => super::binding_fence_rules::binding_authority_start_rule(authority, None),
    }
}

pub open spec fn command_association_lookup_rule(
    binding: &str, generation: u64, agent: &str, result: Option<CommandAssociationLookup<'_>>,
) -> bool {
    match result {
        Some(filter) => filter.binding.0@ == "binding_id"@ && filter.binding.1@ == binding@
            && filter.generation.0@ == "generation"@ && filter.generation.1 as int == generation as int
            && filter.agent.0@ == "record.agent_id"@ && filter.agent.1@ == agent@,
        None => generation > i64::MAX as u64,
    }
}

pub open spec fn command_retry_authority_rule<T>(
    authority: T, accepted: bool, result: Option<T>,
) -> bool {
    (accepted && result == Some(authority)) || (!accepted && result is None)
}

}
