//! Encode binding MongoDB records and check their indexed identity on readback.
use crate::rules::binding_admission_records::{
    binding_document_address, binding_envelope, binding_reset_decode,
};
use crate::rules::binding_bson_rules::{
    binding_save_bson, conversation_save_bson, BindingSaveAction, ConversationKey,
    ConversationWriteAction, Field,
};
use crate::rules::binding_fence_rules::{
    conversation_address, conversation_fresh_admission, parent_fence, ConversationAdmissionState,
};
use crate::rules::binding_index::{check_index, IndexCheck};
use cma_core_store::binding_version::integer;
use cma_kit_mongo::record_bson;
use layer2_core::sandbox::{
    binding::{
        store::{binding_has_work, conversation_has_work, conversation_storage_key_for},
        BindingConversation, BindingConversationState, ConversationResetState, ProviderBinding,
    },
    store::SandboxStoreError,
};
use mongodb::bson::{doc, Document};

pub const RESET_STATE_FIELD: &str = "conversation_resets_v1";

// formal: core — Decode the retained field, then apply Layer 2 format validation before defaulting absent state. | BSON and Layer 2 reset state | rules::binding_admission_records::binding_reset_decode
pub fn read_reset_state(
    binding: &ProviderBinding,
    row: &Document,
) -> Result<ConversationResetState, SandboxStoreError> {
    let state = binding_reset_decode(
        row.get(RESET_STATE_FIELD)
            .map(|value| mongodb::bson::deserialize_from_bson(value.clone())),
    )
    .map_err(|reason| SandboxStoreError::Corrupt(reason.into()))?;
    ConversationResetState::validate_format(binding, state.as_ref())
        .map_err(SandboxStoreError::Corrupt)?;
    Ok(state.unwrap_or_default())
}

// formal: core — Supply the verified binding identity and schema to the retained BSON encoder. | BSON and Layer 2 binding | rules::binding_admission_records::binding_document_address
pub fn binding_document(
    value: &ProviderBinding,
    document_schema_version: i64,
) -> Result<Document, SandboxStoreError> {
    let (id, schema) = binding_document_address(&value.binding_id, document_schema_version);
    encode_binding_document(value, Field(id.0, id.1), Field(schema.0, schema.1))
}

// formal: core — Validate and serialize the original binding with the verified signed revisions and field names. | BSON and Layer 2 binding | rules::binding_admission_records::binding_envelope
fn encode_binding_document(
    value: &ProviderBinding,
    id: Field<&str>,
    schema: Field<i64>,
) -> Result<Document, SandboxStoreError> {
    value.validate().map_err(SandboxStoreError::Corrupt)?;
    let revision = integer(value.revision)?;
    let generation = integer(value.generation)?;
    let fields = binding_envelope(revision, generation, binding_has_work(value));
    Ok(doc! {
        (id.0): id.1, (schema.0): schema.1,
        (fields.revision.0): fields.revision.1, (fields.generation.0): fields.generation.1,
        (fields.pending.0): fields.pending.1, (fields.record): record_bson(value).map_err(SandboxStoreError::Corrupt)?
    })
}

// Proof open — Prove the aggregate refusal precedence and the BSON identity and pending field observations passed to the verified index rule.
pub fn binding_record(
    doc: &Document,
    value: ProviderBinding,
) -> Result<ProviderBinding, SandboxStoreError> {
    value.validate().map_err(SandboxStoreError::Corrupt)?;
    check_document_index(
        doc,
        doc.get_str("_id").ok() == Some(value.binding_id.as_str()),
        value.revision,
        value.generation,
        binding_has_work(&value),
        "binding index disagrees with its record",
    )?;
    Ok(value)
}

// Proof open — Prove the conversation validity, retained partition and version ordering before the BSON writer runs.
pub fn conversation_document(
    value: &BindingConversation,
    document_schema_version: i64,
) -> Result<Document, SandboxStoreError> {
    let plan = conversation_save_bson(
        &value.binding_id,
        value.generation,
        &value.conversation_id,
        None,
        document_schema_version,
    );
    encode_conversation_document(value, plan.key, plan.schema).map(|(document, _)| document)
}

// formal: core — Validate and serialize the original conversation with its supplied compound key and verified signed revisions. | BSON and Layer 2 conversation | rules::binding_admission_records::binding_envelope
fn encode_conversation_document(
    value: &BindingConversation,
    key: Field<ConversationKey<'_>>,
    schema: Field<i64>,
) -> Result<(Document, String), SandboxStoreError> {
    value.validate().map_err(SandboxStoreError::Corrupt)?;
    let key_value =
        conversation_storage_key_for(key.1.binding, key.1.generation, key.1.conversation);
    let generation = integer(value.generation)?;
    let revision = integer(value.revision)?;
    let fields = binding_envelope(revision, generation, conversation_has_work(value));
    let document = doc! {
        (key.0): key_value.as_str(), (schema.0): schema.1,
        "binding_id": &value.binding_id, (fields.generation.0): fields.generation.1, "conversation_id": &value.conversation_id,
        (fields.revision.0): fields.revision.1, (fields.pending.0): fields.pending.1,
        (fields.record): record_bson(value).map_err(SandboxStoreError::Corrupt)?
    };
    Ok((document, key_value))
}

// formal: blocked — Render the submitted child key. | Layer 2 uses Rust decimal formatting | rules::binding_fence_rules::conversation_address proves the exact binding, generation and conversation inputs. | binding_documents::binding_conversation_document_preserves_exact_partition_identity
pub(super) fn conversation_record_key(value: &BindingConversation) -> String {
    let (binding, generation, conversation) =
        conversation_address(&value.binding_id, value.generation, &value.conversation_id);
    conversation_storage_key_for(binding, generation, conversation)
}

/// Build the exact retained parent selector and admission increment.
/// The caller applies it in the same session as the conversation write.
// formal: blocked — Render the parent revision gate and increment to BSON. | mongodb::bson::doc! | rules::binding_fence_rules::parent_fence proves the retained identity, version, schema, range refusal and increment. | binding_documents::binding_conversation_write_pins_admission_and_revision_fence
pub fn parent_fence_documents(
    id: &str,
    revision: u64,
    schema: i64,
) -> Result<(Document, Document), SandboxStoreError> {
    let fence = parent_fence(id, revision, schema)
        .map_err(|reason| SandboxStoreError::Corrupt(reason.into()))?;
    Ok((
        doc! {"_id": fence.id, "revision": fence.expected_revision, "document_schema_version": fence.schema_version},
        doc! {"$inc": {"admission_fence": fence.advance}},
    ))
}

/// Select the fresh-admission check for the existing conversation transaction.
// formal: core — Project the Layer 2 lifecycle state and supplied revision into the admission rule. | rules::binding_fence_rules::conversation_fresh_admission
pub fn conversation_requires_fresh_admission(
    expected: Option<u64>,
    found: bool,
    state: &BindingConversationState,
) -> bool {
    let state = match state {
        BindingConversationState::Provisioning => ConversationAdmissionState::Provisioning,
        BindingConversationState::Ready => ConversationAdmissionState::Ready,
        BindingConversationState::Failed => ConversationAdmissionState::Failed,
        BindingConversationState::Retiring => ConversationAdmissionState::Retiring,
        BindingConversationState::Retired => ConversationAdmissionState::Retired,
    };
    conversation_fresh_admission(expected, found, state)
}

#[derive(Debug)]
pub enum ConversationSaveDocuments {
    Insert(Document),
    Replace {
        filter: Document,
        document: Document,
    },
}

/// Build the write from the validated conversation and the caller's expected revision.
// formal: blocked — Encode the prepared conversation write. | mongodb::bson::doc!, the retained record codec and Layer 2 key formatting | conversation_save_bson selects insertion or the complete replacement fence and retains the record schema. | binding_documents::binding_conversation_write_pins_admission_and_revision_fence
pub fn conversation_save_documents(
    value: &BindingConversation,
    expected: Option<u64>,
    document_schema_version: i64,
) -> Result<ConversationSaveDocuments, SandboxStoreError> {
    let plan = conversation_save_bson(
        &value.binding_id,
        value.generation,
        &value.conversation_id,
        expected,
        document_schema_version,
    );
    let key_field = plan.key.0;
    let (document, key) = encode_conversation_document(value, plan.key, plan.schema)?;
    match plan.action {
        ConversationWriteAction::Insert => Ok(ConversationSaveDocuments::Insert(document)),
        ConversationWriteAction::Replace(revision) => Ok(ConversationSaveDocuments::Replace {
            filter: doc! {(key_field): key, (revision.0): revision.1},
            document,
        }),
        ConversationWriteAction::RevisionOutOfRange => Err(SandboxStoreError::Corrupt(
            "binding version exceeds the BSON integer range".into(),
        )),
    }
}

// Proof open — Prove the conversation validity and exact BSON identity and pending observations before the verified index rule.
pub fn conversation_record(
    doc: &Document,
    value: BindingConversation,
) -> Result<BindingConversation, SandboxStoreError> {
    value.validate().map_err(SandboxStoreError::Corrupt)?;
    check_document_index(
        doc,
        doc.get_str("_id").ok() == Some(conversation_record_key(&value).as_str())
            && doc.get_str("binding_id").ok() == Some(value.binding_id.as_str())
            && doc.get_str("conversation_id").ok() == Some(value.conversation_id.as_str()),
        value.revision,
        value.generation,
        conversation_has_work(&value),
        "binding conversation index disagrees with its record",
    )?;
    Ok(value)
}

// formal: core — Read BSON longs and pending bit and preserve the exact index refusal selected by the pure check. | rules::binding_index::check_index
fn check_document_index(
    doc: &Document,
    identity: bool,
    revision: u64,
    generation: u64,
    pending: bool,
    index_error: &str,
) -> Result<(), SandboxStoreError> {
    match check_index(
        identity,
        revision,
        generation,
        doc.get_i64("revision").ok(),
        doc.get_i64("generation").ok(),
        pending,
        doc.get_bool("pending").ok(),
    ) {
        IndexCheck::Match => Ok(()),
        IndexCheck::Mismatch => Err(SandboxStoreError::Corrupt(index_error.into())),
        IndexCheck::VersionOutOfRange => Err(SandboxStoreError::Corrupt(
            "binding version exceeds the BSON integer range".into(),
        )),
    }
}

/// Build the retained key and revision updates for the caller's validated binding write.
// formal: blocked — Encode the prepared binding write. | mongodb::bson::doc! and the Layer 2 record codec | binding_save_bson selects the complete filter, update operators, ordered history and refusals. | binding_documents::binding_save_documents_pin_schema_fence_and_retained_key_order
pub fn binding_save_documents(
    value: &ProviderBinding,
    expected_revision: Option<u64>,
    previous_key: Option<&str>,
    schema_version: i64,
) -> Result<BindingSaveDocuments, SandboxStoreError> {
    let plan = binding_save_bson(
        &value.binding_id,
        expected_revision,
        previous_key,
        &value.key_sha256,
        schema_version,
    );
    let mut document = encode_binding_document(value, plan.id, plan.schema)?;
    match plan.action {
        BindingSaveAction::Insert(Field(history, [key])) => {
            document.insert(history, vec![key]);
            Ok(BindingSaveDocuments::Insert(document))
        }
        BindingSaveAction::Update(write) => {
            document.remove(plan.id.0);
            let Field(add, Field(history, Field(each, [previous, next]))) = write.history;
            Ok(BindingSaveDocuments::Update {
                filter: doc! {
                    (plan.id.0): plan.id.1,
                    (write.revision.0): write.revision.1,
                    (plan.schema.0): plan.schema.1,
                },
                update: doc! {
                    (write.set): document,
                    (add): {(history): {(each): [previous, next]}},
                },
            })
        }
        BindingSaveAction::Conflict => Err(SandboxStoreError::Conflict),
        BindingSaveAction::RevisionOutOfRange => Err(SandboxStoreError::Corrupt(
            "binding version exceeds the BSON integer range".into(),
        )),
    }
}

#[derive(Debug)]
pub enum BindingSaveDocuments {
    Insert(Document),
    Update { filter: Document, update: Document },
}
