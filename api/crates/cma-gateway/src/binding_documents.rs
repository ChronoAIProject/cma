//! Encode binding MongoDB records and check their indexed identity on readback.
use crate::rules::binding_fence_rules::{
    binding_save_plan, conversation_address, conversation_fresh_admission,
    conversation_write_revision, parent_fence, BindingSavePlan, ConversationAdmissionState,
    ConversationWrite,
};
use crate::rules::binding_index::{check_index, IndexCheck};
use cma_kit_mongo::{record_bson, signed};
use layer2_core::sandbox::{
    binding::{
        store::{binding_has_work, conversation_has_work, conversation_storage_key_for},
        BindingConversation, BindingConversationState, ConversationResetState, ProviderBinding,
    },
    store::SandboxStoreError,
};
use mongodb::bson::{doc, Document};

pub const RESET_STATE_FIELD: &str = "conversation_resets_v1";

// Proof open — Bind the BSON field, exact decoder refusal and aggregate format validation independently.
pub fn read_reset_state(
    binding: &ProviderBinding,
    row: &Document,
) -> Result<ConversationResetState, SandboxStoreError> {
    let state: Option<ConversationResetState> = row
        .get(RESET_STATE_FIELD)
        .map(|value| mongodb::bson::deserialize_from_bson(value.clone()))
        .transpose()
        .map_err(|_| SandboxStoreError::Corrupt("invalid conversation reset state".into()))?;
    ConversationResetState::validate_format(binding, state.as_ref())
        .map_err(SandboxStoreError::Corrupt)?;
    Ok(state.unwrap_or_default())
}

// Proof open — Prove the aggregate validity and ordered BSON envelope writes before Serde serializes the retained record.
pub fn binding_document(
    value: &ProviderBinding,
    document_schema_version: i64,
) -> Result<Document, SandboxStoreError> {
    value.validate().map_err(SandboxStoreError::Corrupt)?;
    Ok(
        doc! {"_id": &value.binding_id, "document_schema_version": document_schema_version,
        "revision": integer(value.revision)?, "generation": integer(value.generation)?,
        "pending": binding_has_work(value), "record": record_bson(value).map_err(SandboxStoreError::Corrupt)?},
    )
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
    value.validate().map_err(SandboxStoreError::Corrupt)?;
    Ok(
        doc! {"_id": conversation_record_key(value), "document_schema_version": document_schema_version,
        "binding_id": &value.binding_id, "generation": integer(value.generation)?, "conversation_id": &value.conversation_id,
        "revision": integer(value.revision)?, "pending": conversation_has_work(value),
        "record": record_bson(value).map_err(SandboxStoreError::Corrupt)?},
    )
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
// formal: blocked — Encode a conversation insert or revision-fenced replacement. | mongodb::bson::doc! and Layer 2's Serde record encoder | rules::binding_fence_rules::conversation_write_revision proves which write to use and its exact expected revision. The wrapper encodes the retained record and uses the existing signed BSON conversion for the revision fence. | binding_documents::binding_conversation_write_pins_admission_and_revision_fence
pub fn conversation_save_documents(
    value: &BindingConversation,
    expected: Option<u64>,
    document_schema_version: i64,
) -> Result<ConversationSaveDocuments, SandboxStoreError> {
    let document = conversation_document(value, document_schema_version)?;
    match conversation_write_revision(expected) {
        ConversationWrite::Insert => Ok(ConversationSaveDocuments::Insert(document)),
        ConversationWrite::Replace(revision) => Ok(ConversationSaveDocuments::Replace {
            filter: doc! {"_id": conversation_record_key(value), "revision": integer(revision)?},
            document,
        }),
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

// formal: blocked — Convert a binding version to a signed BSON integer or preserve the field-specific range refusal. | BSON error conversion | cma-kit-mongo integer::signed_value proves the range and value. The remaining wrapper renders the field name through Rust format! and constructs the legacy SandboxStoreError. | binding_documents::binding_document_preserves_typed_bson_and_refusal_priority
pub fn integer(value: u64) -> Result<i64, SandboxStoreError> {
    signed(value, "binding version").map_err(SandboxStoreError::Corrupt)
}

/// Build the retained key and revision updates for the caller's validated binding write.
// formal: blocked — Write the binding record and retained key history in BSON. | mongodb::bson::doc! and the Layer 2 record codec | rules::binding_fence_rules::binding_save_plan proves the signed revision fence, missing-key refusal and exact ordered history. The plan proves signed range refusal before missing prior key. The wrapper encodes the record first and renders the plan as BSON. | binding_documents::binding_save_documents_pin_schema_fence_and_retained_key_order
pub fn binding_save_documents(
    value: &ProviderBinding,
    expected_revision: Option<u64>,
    previous_key: Option<&str>,
    schema_version: i64,
) -> Result<BindingSaveDocuments, SandboxStoreError> {
    let mut document = binding_document(value, schema_version)?;
    match binding_save_plan(expected_revision, previous_key, &value.key_sha256) {
        BindingSavePlan::Insert(key) => {
            document.insert("key_history", vec![key]);
            Ok(BindingSaveDocuments::Insert(document))
        }
        BindingSavePlan::Update {
            revision,
            previous_key,
            next_key,
        } => {
            document.remove("_id");
            Ok(BindingSaveDocuments::Update {
                filter: doc! {
                    "_id": &value.binding_id,
                    "revision": revision,
                    "document_schema_version": schema_version,
                },
                update: doc! {
                    "$set": document,
                    "$addToSet": {"key_history": {"$each": [previous_key, next_key]}},
                },
            })
        }
        BindingSavePlan::Conflict => Err(SandboxStoreError::Conflict),
        BindingSavePlan::RevisionOutOfRange => Err(SandboxStoreError::Corrupt(
            "binding version exceeds the BSON integer range".into(),
        )),
    }
}

#[derive(Debug)]
pub enum BindingSaveDocuments {
    Insert(Document),
    Update { filter: Document, update: Document },
}
