use cma_gateway::{binding_bson_rules::*, binding_fence_rules::PendingBindingRecords};
use vstd::prelude::*;

verus! {

pub fn check_pending_binding_query(records: PendingBindingRecords, cursor: Option<&str>, limit: u16) {
    let result = pending_binding_query(records, cursor, limit);
    let binding = pending_binding_query(PendingBindingRecords::Bindings, Some("after"), 200);
    let conversation = pending_binding_query(PendingBindingRecords::Conversations, None, 1);
    let refused = pending_binding_query(PendingBindingRecords::Bindings, None, 0);
    let ghost planned_result = result;
    let ghost exact = match planned_result {
        Ok(query) => query.sort.0@ == "_id"@ && query.sort.1 == 1 && query.limit as int == limit
            && query.pending.0@ == "pending"@ && query.pending.1
            && (query.recoverable is Some) == (records is Bindings)
            && (match (cursor, query.cursor) {
                (None, None) => true,
                (Some(id), Some(cursor)) => cursor.0@ == "_id"@ && cursor.1.0@ == "$gt"@ && cursor.1.1@ == id@,
                _ => false,
            }),
        Err(reason) => reason@ == "binding page limit must be between 1 and 200"@
            && (limit == 0 || limit > 200),
    };
    let ghost failed = binding->Ok_0.recoverable->Some_0;
    assert(exact && refused is Err && binding is Ok && conversation is Ok
        && failed.disjunction@ == "$or"@ && failed.state.0@ == "record.state.status"@
        && failed.state.1@ == "failed"@ && failed.work.0@ == "record.work"@ && failed.work.1@ == "idle"@
        && failed.previous.0@ == "record.previous"@ && failed.existing_agent.0@ == "record.existing_agent"@
        && failed.environment.0@ == "record.profile.environment"@ && failed.environment.1.0@ == "$ne"@
        && binding->Ok_0.cursor->Some_0.1.1@ == "after"@
        && conversation->Ok_0.recoverable is None
        && conversation->Ok_0.cursor is None); // checks pending_binding_query_rule with binding_bson_cases::check_pending_binding_query in binding_documents::pending_binding_pages_preserve_probe_and_find_predicates
}

pub fn check_preparation_parent_write(id: &str, revision: u64, schema: u16) {
    let result = preparation_parent_write(id, revision, schema);
    let sandbox = preparation_parent_write("sandbox", 7, 117u16);
    let workspace = preparation_parent_write("workspace", 9, 22u16);
    let refused = preparation_parent_write("workspace", u64::MAX, 22u16);
    let ghost planned_result = result;
    let ghost exact = match planned_result {
        Some(write) => write.id.0@ == "_id"@ && write.id.1@ == id@
            && write.schema.0@ == "document_schema_version"@ && write.schema.1 == schema
            && write.revision.0@ == "revision"@ && write.revision.1 as int == revision
            && write.channel_cleanup.0@ == "channel_reuse_cleanup_execution"@
            && write.workspace_cleanup.0@ == "owned_workspace_cleanup_admission_v1"@
            && write.channel_cleanup.1.0@ == "$exists"@ && !write.channel_cleanup.1.1
            && write.workspace_cleanup.1.0@ == "$exists"@ && !write.workspace_cleanup.1.1
            && write.increment.0@ == "$inc"@ && write.increment.1.0@ == "binding_preparation_fence"@
            && write.increment.1.1 == 1,
        None => revision > i64::MAX as u64,
    };
    assert(exact && sandbox is Some && sandbox->Some_0.schema.1 == 117
        && workspace is Some && workspace->Some_0.schema.1 == 22 && refused is None); // checks preparation_parent_write_rule with binding_bson_cases::check_preparation_parent_write in binding_documents::binding_preparation_pins_authority_and_parent_fences
}

pub fn check_conversation_save_bson(
    binding: &str, generation: u64, conversation: &str, expected: Option<u64>, schema: i64,
) {
    let actual = conversation_save_bson(binding, generation, conversation, expected, schema);
    let insert = conversation_save_bson("b", 1, "c", None, -7);
    let update = conversation_save_bson("b", 9, "c", Some(21), 3);
    let refusal = conversation_save_bson("b", 1, "c", Some(u64::MAX), 3);
    let ghost planned_action = actual.action;
    let ghost exact = match planned_action {
        ConversationWriteAction::Insert => expected is None,
        ConversationWriteAction::RevisionOutOfRange => expected matches Some(r) && r > i64::MAX as u64,
        ConversationWriteAction::Replace(field) => expected matches Some(r)
            && field.0@ == "revision"@ && field.1 as int == r,
    };
    let ghost update_action = update.action;
    let ghost update_exact = match update_action {
        ConversationWriteAction::Replace(field) => field.1 == 21,
        _ => false,
    };
    assert(actual.schema.0@ == "document_schema_version"@ && actual.schema.1 == schema
        && actual.key.0@ == "_id"@ && actual.key.1.binding@ == binding@
        && actual.key.1.generation == generation && actual.key.1.conversation@ == conversation@
        && exact && insert.schema.1 == -7 && insert.action is Insert
        && update_exact && refusal.action is RevisionOutOfRange); // checks conversation_save_bson_rule with binding_bson_cases::check_conversation_save_bson in binding_documents::binding_conversation_write_pins_admission_and_revision_fence
}

pub fn check_binding_save_bson(id: &str, expected: Option<u64>, prior: Option<&str>, current: &str, schema: i64) {
    let actual = binding_save_bson(id, expected, prior, current, schema);
    let insert = binding_save_bson("b", None, None, "current", 3);
    let update = binding_save_bson("b", Some(9), Some("prior"), "current", -4);
    let missing = binding_save_bson("b", Some(9), None, "current", 3);
    let overflow = binding_save_bson("b", Some(u64::MAX), None, "current", 3);
    let ghost planned_action = actual.action;
    let ghost exact = match planned_action {
        BindingSaveAction::Insert(history) => expected is None && history.0@ == "key_history"@
            && history.1@[0]@ == current@,
        BindingSaveAction::Update(write) => {
            &&& (expected matches Some(r) && r as int == write.revision.1 as int)
            &&& write.revision.0@ == "revision"@
            &&& write.set@ == "$set"@
            &&& write.history.0@ == "$addToSet"@ && write.history.1.0@ == "key_history"@
            &&& write.history.1.1.0@ == "$each"@
            &&& (prior matches Some(key) && write.history.1.1.1@[0]@ == key@)
            &&& write.history.1.1.1@[1]@ == current@
        },
        BindingSaveAction::Conflict => expected matches Some(r) && r <= i64::MAX as u64 && prior is None,
        BindingSaveAction::RevisionOutOfRange => expected matches Some(r) && r > i64::MAX as u64,
    };
    let ghost update_action = update.action;
    let ghost update_exact = match update_action {
        BindingSaveAction::Update(write) => write.history.1.1.1@[0]@ == "prior"@
            && write.history.1.1.1@[1]@ == "current"@,
        _ => false,
    };
    assert(exact && actual.id.0@ == "_id"@ && actual.id.1@ == id@
        && actual.schema.0@ == "document_schema_version"@ && actual.schema.1 == schema
        && insert.action is Insert && update_exact && update.schema.1 == -4 && missing.action is Conflict
        && overflow.action is RevisionOutOfRange); // checks binding_save_bson_rule with binding_bson_cases::check_binding_save_bson in binding_documents::binding_save_documents_pin_schema_fence_and_retained_key_order
}

pub fn check_command_binding_lookup() {
    let prefix: &[u8] = &[b'b', b'i', b'n', b'd', b'i', b'n', b'g', b':'];
    let wrong: &[u8] = &[b'B', b'i', b'n', b'd', b'i', b'n', b'g', b':'];
    let found = command_binding_lookup(prefix);
    let foreign = command_binding_lookup(wrong);
    proof {
        assert(prefix@ =~= seq![b'b', b'i', b'n', b'd', b'i', b'n', b'g', b':']);
        assert(wrong@[0] != prefix@[0]);
    }
    assert(found is Some && found->Some_0.start == 8 && found->Some_0.key@ == "_id"@
        && foreign is None); // checks command_binding_lookup_rule with binding_bson_cases::check_command_binding_lookup in binding_documents::continuation_retry_lookup_keeps_missing_and_corrupt_associations_distinct
}

pub fn check_command_association_lookup(binding: &str, generation: u64, agent: &str) {
    let actual = command_association_lookup(binding, generation, agent);
    let accepted = command_association_lookup("b", 9, "agent");
    let overflow = command_association_lookup("b", u64::MAX, "agent");
    let ghost planned_filter = actual;
    let ghost actual_exact = match planned_filter {
        Some(filter) => filter.binding.0@ == "binding_id"@ && filter.binding.1@ == binding@
            && filter.generation.0@ == "generation"@ && filter.generation.1 as int == generation
            && filter.agent.0@ == "record.agent_id"@ && filter.agent.1@ == agent@,
        None => generation > i64::MAX as u64,
    };
    assert(actual_exact && accepted is Some && accepted->Some_0.binding.1@ == "b"@
        && accepted->Some_0.agent.1@ == "agent"@ && accepted->Some_0.generation.1 == 9
        && overflow is None); // checks command_association_lookup_rule with binding_bson_cases::check_command_association_lookup in binding_documents::continuation_retry_lookup_keeps_missing_and_corrupt_associations_distinct
}

pub fn check_command_retry_authority(value: u32, accepted: bool) {
    let actual = command_retry_authority(value, accepted);
    let exact = command_retry_authority(17u32, true);
    let refused = command_retry_authority(17u32, false);
    let ghost expected = if accepted { Some(value) } else { None };
    assert(actual == expected && exact == Some(17u32) && refused is None); // checks command_retry_authority_rule with binding_bson_cases::check_command_retry_authority in binding_documents::continuation_retry_lookup_keeps_missing_and_corrupt_associations_distinct
}

}
