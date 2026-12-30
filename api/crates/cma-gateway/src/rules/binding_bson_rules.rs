//! Choose the MongoDB selectors before encoding them as BSON.

use super::binding_fence_rules::{
    binding_save_plan, conversation_address, conversation_write_revision,
    pending_binding_page_inputs, preparation_parent_fence, BindingSavePlan, ConversationWrite,
    PendingBindingFilter, PendingBindingRecords,
};
use cma_kit_mongo::integer::signed_value;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("binding_bson_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct Field<T>(pub &'static str, pub T);

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct Null;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RecoverableBindings {
    pub disjunction: &'static str,
    pub state: Field<&'static str>,
    pub work: Field<&'static str>,
    pub previous: Field<Null>,
    pub existing_agent: Field<Null>,
    pub environment: Field<Field<Null>>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PendingBindingQuery<'a> {
    pub pending: Field<bool>,
    pub recoverable: Option<RecoverableBindings>,
    pub cursor: Option<Field<Field<&'a str>>>,
    pub sort: Field<i32>,
    pub limit: i64,
}

/// The probe and page share the same pending predicate. Only binding rows can
/// also be recovered from the failed, idle state.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pending_binding_query_rule(records, after, limit, result)))]
pub fn pending_binding_query<'a>(
    records: PendingBindingRecords,
    after: Option<&'a str>,
    limit: u16,
) -> Result<PendingBindingQuery<'a>, &'static str> {
    let (family, after, limit) = pending_binding_page_inputs(records, after, limit)?;
    let recoverable = match family {
        PendingBindingFilter::PendingOrRecoverable => Some(RecoverableBindings {
            disjunction: "$or",
            state: Field("record.state.status", "failed"),
            work: Field("record.work", "idle"),
            previous: Field("record.previous", Null),
            existing_agent: Field("record.existing_agent", Null),
            environment: Field("record.profile.environment", Field("$ne", Null)),
        }),
        PendingBindingFilter::PendingOnly => None,
    };
    let cursor = match after {
        Some(id) => Some(Field("_id", Field("$gt", id))),
        None => None,
    };
    Ok(PendingBindingQuery {
        pending: Field("pending", true),
        recoverable,
        cursor,
        sort: Field("_id", 1),
        limit,
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PreparationParentWrite<'a, Schema> {
    pub id: Field<&'a str>,
    pub revision: Field<i64>,
    pub schema: Field<Schema>,
    pub channel_cleanup: Field<Field<bool>>,
    pub workspace_cleanup: Field<Field<bool>>,
    pub increment: Field<Field<i64>>,
}

/// Retain the caller's schema value and require both cleanup fields to be absent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures preparation_parent_write_rule(id, revision, schema, result)))]
pub fn preparation_parent_write<'a, Schema>(
    id: &'a str,
    revision: u64,
    schema: Schema,
) -> Option<PreparationParentWrite<'a, Schema>> {
    let parent = preparation_parent_fence(id, revision);
    let revision = signed_value(parent.revision)?;
    Some(PreparationParentWrite {
        id: Field("_id", parent.id),
        revision: Field("revision", revision),
        schema: Field("document_schema_version", schema),
        channel_cleanup: Field(
            "channel_reuse_cleanup_execution",
            Field("$exists", parent.channel_reuse_cleanup_exists),
        ),
        workspace_cleanup: Field(
            "owned_workspace_cleanup_admission_v1",
            Field("$exists", parent.workspace_cleanup_admission_exists),
        ),
        increment: Field("$inc", Field("binding_preparation_fence", parent.increment)),
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ConversationKey<'a> {
    pub binding: &'a str,
    pub generation: u64,
    pub conversation: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ConversationWriteAction {
    Insert,
    Replace(Field<i64>),
    RevisionOutOfRange,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ConversationSave<'a> {
    pub key: Field<ConversationKey<'a>>,
    pub schema: Field<i64>,
    pub action: ConversationWriteAction,
}

/// A conversation replacement uses the same compound key as the record and an
/// expected revision. The schema belongs to the replacement document.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures conversation_save_bson_rule(binding, generation, conversation, expected, schema, result)))]
pub fn conversation_save_bson<'a>(
    binding: &'a str,
    generation: u64,
    conversation: &'a str,
    expected: Option<u64>,
    schema: i64,
) -> ConversationSave<'a> {
    let (binding, generation, conversation) =
        conversation_address(binding, generation, conversation);
    let action = match conversation_write_revision(expected) {
        ConversationWrite::Insert => ConversationWriteAction::Insert,
        ConversationWrite::Replace(revision) => match signed_value(revision) {
            Some(revision) => ConversationWriteAction::Replace(Field("revision", revision)),
            None => ConversationWriteAction::RevisionOutOfRange,
        },
    };
    ConversationSave {
        key: Field(
            "_id",
            ConversationKey {
                binding,
                generation,
                conversation,
            },
        ),
        schema: Field("document_schema_version", schema),
        action,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct BindingUpdate<'a> {
    pub revision: Field<i64>,
    pub set: &'static str,
    pub history: Field<Field<Field<[&'a str; 2]>>>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum BindingSaveAction<'a> {
    Insert(Field<[&'a str; 1]>),
    Update(BindingUpdate<'a>),
    Conflict,
    RevisionOutOfRange,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct BindingSave<'a> {
    pub id: Field<&'a str>,
    pub schema: Field<i64>,
    pub action: BindingSaveAction<'a>,
}

/// Preserve existing key history by appending the outgoing and incoming keys in
/// order. The existing binding schema is part of the update filter.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_save_bson_rule(id, expected, prior, current, schema, result)))]
pub fn binding_save_bson<'a>(
    id: &'a str,
    expected: Option<u64>,
    prior: Option<&'a str>,
    current: &'a str,
    schema: i64,
) -> BindingSave<'a> {
    let action = match binding_save_plan(expected, prior, current) {
        BindingSavePlan::Insert(key) => BindingSaveAction::Insert(Field("key_history", [key])),
        BindingSavePlan::Update {
            revision,
            previous_key,
            next_key,
        } => BindingSaveAction::Update(BindingUpdate {
            revision: Field("revision", revision),
            set: "$set",
            history: Field(
                "$addToSet",
                Field("key_history", Field("$each", [previous_key, next_key])),
            ),
        }),
        BindingSavePlan::Conflict => BindingSaveAction::Conflict,
        BindingSavePlan::RevisionOutOfRange => BindingSaveAction::RevisionOutOfRange,
    };
    BindingSave {
        id: Field("_id", id),
        schema: Field("document_schema_version", schema),
        action,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CommandBindingLookup {
    pub start: usize,
    pub key: &'static str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CommandAssociationLookup<'a> {
    pub binding: Field<&'a str>,
    pub generation: Field<i64>,
    pub agent: Field<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures command_binding_lookup_rule(authority@, result)))]
pub fn command_binding_lookup(authority: &[u8]) -> Option<CommandBindingLookup> {
    let start = super::binding_fence_rules::binding_authority_start(authority)?;
    Some(CommandBindingLookup { start, key: "_id" })
}

/// Scope the association to the requested binding and Agent in the generation
/// of the observed parent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures command_association_lookup_rule(binding, generation, agent, result)))]
pub fn command_association_lookup<'a>(
    binding: &'a str,
    generation: u64,
    agent: &'a str,
) -> Option<CommandAssociationLookup<'a>> {
    Some(CommandAssociationLookup {
        binding: Field("binding_id", binding),
        generation: Field("generation", signed_value(generation)?),
        agent: Field("record.agent_id", agent),
    })
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures command_retry_authority_rule(authority, accepted, result)))]
pub fn command_retry_authority<T>(authority: T, accepted: bool) -> Option<T> {
    if accepted {
        Some(authority)
    } else {
        None
    }
}
