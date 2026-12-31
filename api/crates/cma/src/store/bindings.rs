//! Durable binding reservations share the Sandbox transaction boundary.
use cma_gateway::binding_documents::{binding_save_documents, BindingSaveDocuments};
use cma_gateway::binding_store::{
    binding_by_id, binding_driver_error as driver, conversation_by_id, conversation_for_agent,
    conversation_page, inspect_binding_schema, require_single_binding_match, BindingKeyReader,
    BindingSafety, BindingSchemaFinding, ConversationWriteContext, PendingBindingPage,
    PendingBindingRecords,
};
use futures_util::TryStreamExt;
use layer2_core::sandbox::binding::store::validate_binding_write;
#[cfg(test)]
use layer2_core::sandbox::binding::store::{conversation_storage_key, validate_conversation_write};
use layer2_core::sandbox::binding::{BindingConversation, BindingStore, ProviderBinding};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::StoreError;
use mongodb::{
    bson::{doc, Document},
    ClientSession, Collection, Database,
};

use super::durability::majority_collection;
use super::sandbox_mongo::MongoSandboxStore;
use super::schema::{
    self, Assessment, Contract, SchemaFinding, StartupObserver, DOCUMENT_SCHEMA_VERSION,
};
#[cfg(test)]
use mongodb::IndexModel;
mod associations;
mod commands;
mod custody;
#[path = "bindings/schema/indexes_v1.rs"]
pub(in crate::store) mod indexes_v1;
#[cfg(test)]
#[path = "bindings/key_classification/tests.rs"]
mod key_classification_tests;
mod profile_transfer;
mod reprovision;
mod reset;
#[cfg(test)]
mod reset_reader_tests;
#[cfg(test)]
mod reset_tests;
mod retry;
mod rotation;
mod tools;
pub(crate) use custody::MongoBindingCredentials;
pub(in crate::store) use retry::BindingTransactionError;
pub(crate) use tools::MongoProviderToolSource;
/// Supply the application schema version and decoder to the Gateway binding codecs.
pub(in crate::store) mod documents {
    use super::{BindingConversation, ProviderBinding, SandboxStoreError, DOCUMENT_SCHEMA_VERSION};
    use crate::store::sandbox_mongo::read_record;
    pub(super) use cma_core_store::binding_version::integer;
    use cma_gateway::binding_store::{
        read_binding_document, read_binding_record, read_conversation_record,
    };
    use mongodb::bson::Document;

    pub(super) fn binding_document(value: &ProviderBinding) -> Result<Document, SandboxStoreError> {
        cma_gateway::binding_documents::binding_document(value, DOCUMENT_SCHEMA_VERSION)
    }

    pub(super) fn read_binding(doc: Document) -> Result<ProviderBinding, SandboxStoreError> {
        read_binding_document(&doc, read_record)
    }

    pub(super) fn binding_record(doc: &Document) -> Result<ProviderBinding, SandboxStoreError> {
        read_binding_record(doc, read_record)
    }

    pub(in crate::store) fn conversation_document(
        value: &BindingConversation,
    ) -> Result<Document, SandboxStoreError> {
        cma_gateway::binding_documents::conversation_document(value, DOCUMENT_SCHEMA_VERSION)
    }

    pub(super) fn read_conversation(
        doc: Document,
    ) -> Result<BindingConversation, SandboxStoreError> {
        read_conversation_record(&doc, read_record)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn retained_binding_index_uses_bson_long_and_exact_record_identity() {
            let value = super::super::binding_fixture();
            let mut row = binding_document(&value).unwrap();
            assert_eq!(row.get_i64("revision").unwrap(), 1);
            assert_eq!(row.get_i64("generation").unwrap(), 1);
            assert!(!row.get_bool("pending").unwrap());
            assert_eq!(binding_record(&row).unwrap(), value);
            row.insert("generation", 1_i32);
            assert!(matches!(
                binding_record(&row),
                Err(SandboxStoreError::Corrupt(reason)) if reason == "binding index disagrees with its record"
            ));
            let mut out_of_range = value;
            out_of_range.revision = 9_223_372_036_854_775_808;
            assert!(matches!(
                binding_document(&out_of_range),
                Err(SandboxStoreError::Corrupt(reason)) if reason == "binding version exceeds the BSON integer range"
            ));
        }
    }
}
use documents::*;
#[cfg(test)]
mod admission_tests;
#[cfg(test)]
mod association_tests;
#[cfg(test)]
mod ceiling_tests;
#[cfg(test)]
mod existing_tests;
#[cfg(test)]
mod mongo_tests;
#[cfg(test)]
pub(super) use association_tests::attach as attach_association_fixture;
#[cfg(test)]
pub(super) use mongo_tests::{binding as binding_fixture, insert_retained_binding_fixture};
#[cfg(test)]
mod operator_stop_tests;
#[cfg(test)]
mod schema_tests;

const BINDINGS: &str = "provider_bindings";
const CONVERSATIONS: &str = "binding_conversations";
const TOOL_OPENS: &str = "provider_tool_opens";
const TOOL_RELAYS: &str = "provider_tool_relays";

#[derive(Clone)]
pub(super) struct BindingCollections {
    pub(super) safety: BindingSafety,
    pub(super) records: Collection<Document>,
    pub(super) conversations: Collection<Document>,
    pub(super) tool_opens: Collection<Document>,
    pub(super) tool_relays: Collection<Document>,
    pub(super) preparations: Collection<Document>,
}

async fn inspect_schema(database: &Database) -> Result<Assessment<BindingSafety>, SchemaFinding> {
    let assessment = inspect_binding_schema(
        database,
        indexes_v1::COLLECTIONS,
        indexes_v1::LEGACY_AGENT_INDEX,
        schema::inspect_collection,
        indexes_v1::indexes,
        schema::index_contract_v1::missing,
    )
    .await;
    let findings = assessment
        .findings
        .into_iter()
        .map(|finding| match finding {
            BindingSchemaFinding::MissingCollection => SchemaFinding::MissingCollection,
            BindingSchemaFinding::MissingQueryIndex => SchemaFinding::MissingQueryIndex,
            BindingSchemaFinding::MissingUniqueIndex => SchemaFinding::MissingUniqueIndex,
            BindingSchemaFinding::LegacyBindingIndex => SchemaFinding::LegacyBindingIndex,
            BindingSchemaFinding::DefinitionMismatch => SchemaFinding::DefinitionMismatch,
            BindingSchemaFinding::Inspection(finding) => finding,
        })
        .collect();
    Ok(Assessment {
        capability: assessment.capability,
        findings,
    })
}

impl BindingCollections {
    pub(in crate::store) fn transaction_admission(
        &self,
    ) -> cma_gateway::binding_store::BindingTransactionAdmission<'_> {
        cma_gateway::binding_store::BindingTransactionAdmission::new(
            self.fences(),
            read_binding,
            read_conversation,
        )
    }

    pub(super) async fn open(
        database: &Database,
        observer: &mut StartupObserver,
    ) -> Result<Self, StoreError> {
        let assessment = observer
            .assess(Contract::Binding, inspect_schema(database))
            .await?;
        Ok(Self::handles(database, assessment.capability))
    }

    pub(in crate::store) fn handles(database: &Database, safety: BindingSafety) -> Self {
        Self {
            safety,
            records: majority_collection(database, BINDINGS),
            conversations: majority_collection(database, CONVERSATIONS),
            tool_opens: majority_collection(database, TOOL_OPENS),
            tool_relays: majority_collection(database, TOOL_RELAYS),
            preparations: majority_collection(database, reprovision::PREPARATIONS),
        }
    }
}

#[async_trait::async_trait]
impl ConversationWriteContext for MongoSandboxStore {
    // formal: core — Decode with the application schema and verify retained binding evidence. | cma_gateway::rules::binding_index::check_index
    fn decode_binding(&self, row: Document) -> Result<ProviderBinding, SandboxStoreError> {
        read_binding(row)
    }

    // formal: core — Decode with the application schema and verify retained conversation evidence. | cma_gateway::rules::binding_index::check_index
    fn decode_conversation(&self, row: Document) -> Result<BindingConversation, SandboxStoreError> {
        read_conversation(row)
    }

    // Proof open — The platform admission policy and its MongoDB read are shared with the other CMA transactions.
    async fn require_fresh(&self, session: &mut ClientSession) -> Result<(), SandboxStoreError> {
        super::admission_checks::require_fresh(&self.budget_settings, session).await
    }
}

#[async_trait::async_trait]
impl BindingStore for MongoSandboxStore {
    async fn transfer_profile_conversation(
        &self,
        request: layer2_core::sandbox::binding::ProfileTransferRequest,
        enabled: bool,
    ) -> Result<
        layer2_core::sandbox::binding::ProfileTransferReceipt,
        layer2_core::sandbox::binding::BindingError,
    > {
        self.transfer_conversation(request, enabled).await
    }

    async fn conversation_reset_state(
        &self,
        binding: &str,
    ) -> Result<layer2_core::sandbox::binding::ConversationResetState, SandboxStoreError> {
        let row = self
            .bindings
            .records
            .find_one(doc! {"_id":binding})
            .await
            .map_err(driver)?
            .ok_or(SandboxStoreError::NotFound)?;
        reset::read_state(&row)
    }
    async fn reset_binding_conversation(
        &self,
        request: layer2_core::sandbox::binding::ConversationResetRequest,
        enabled: bool,
    ) -> Result<
        layer2_core::sandbox::binding::ConversationResetReceipt,
        layer2_core::sandbox::binding::BindingError,
    > {
        self.reset_conversation(request, enabled).await
    }
    async fn contains_key_hash(&self, hash: &str) -> Result<bool, SandboxStoreError> {
        self.binding_key_reader().contains(hash).await
    }
    async fn classify_worker_key_hash(&self, hash: &str) -> Result<bool, SandboxStoreError> {
        self.binding_key_reader().classify(hash).await
    }
    async fn find_by_key_hash(
        &self,
        hash: &str,
    ) -> Result<Option<ProviderBinding>, SandboxStoreError> {
        self.binding_key_reader()
            .find_live(hash)
            .await?
            .map(read_binding)
            .transpose()
    }
    async fn binding_conversation_for_agent(
        &self,
        binding: &str,
        generation: u64,
        agent: &layer2_core::AgentId,
    ) -> Result<Option<BindingConversation>, SandboxStoreError> {
        conversation_for_agent(
            &self.bindings.conversations,
            self.bindings.safety.associations_verified(),
            binding,
            generation,
            agent,
        )
        .await?
        .map(read_conversation)
        .transpose()
    }

    async fn binding(&self, id: &str) -> Result<Option<ProviderBinding>, SandboxStoreError> {
        binding_by_id(&self.bindings.records, id)
            .await?
            .map(read_binding)
            .transpose()
    }

    async fn save_binding(
        &self,
        expected: Option<u64>,
        next: ProviderBinding,
    ) -> Result<(), SandboxStoreError> {
        let current = self.binding(&next.binding_id).await?;
        if current
            .as_ref()
            .is_none_or(|old| old.key_sha256 != next.key_sha256)
        {
            self.bindings.safety.require_keys()?;
        }
        validate_binding_write(current.as_ref(), expected, &next)?;
        if next.existing_agent.is_none()
            && current
                .as_ref()
                .is_none_or(|old| old.generation != next.generation)
        {
            let creates_home = next.profile.environment.is_some()
                && current
                    .as_ref()
                    .is_none_or(|old| old.sandbox_id != next.sandbox_id);
            crate::store::admission_checks::require_fresh_home_read(
                &self.budget_settings,
                creates_home,
            )
            .await?;
        }
        let previous_key = current.as_ref().map(|row| row.key_sha256.as_str());
        match binding_save_documents(&next, expected, previous_key, DOCUMENT_SCHEMA_VERSION)? {
            BindingSaveDocuments::Update { filter, update } => {
                let result = self
                    .bindings
                    .records
                    .update_one(filter, update)
                    .await
                    .map_err(driver)?;
                require_single_binding_match(result.matched_count)?;
            }
            BindingSaveDocuments::Insert(document) => {
                self.bindings
                    .records
                    .insert_one(document)
                    .await
                    .map_err(driver)?;
            }
        }
        Ok(())
    }

    async fn pending_bindings(
        &self,
        after: Option<&str>,
        limit: u16,
    ) -> Result<Vec<ProviderBinding>, SandboxStoreError> {
        let page = PendingBindingPage::new(PendingBindingRecords::Bindings, after, limit)?;
        if self
            .empty_discovery
            .empty(
                super::empty_discovery::Kind::Bindings,
                &self.bindings.records,
                page.probe_filter().clone(),
            )
            .await
        {
            return Ok(Vec::new());
        }
        let docs: Vec<Document> = page
            .read(&self.bindings.records)
            .await?
            .try_collect()
            .await
            .map_err(driver)?;
        let items: Vec<_> = docs
            .into_iter()
            .map(read_binding)
            .collect::<Result<_, _>>()?;
        self.empty_discovery
            .observed(super::empty_discovery::Kind::Bindings, items.is_empty());
        Ok(items)
    }

    async fn binding_conversation(
        &self,
        binding: &str,
        generation: u64,
        id: &str,
    ) -> Result<Option<BindingConversation>, SandboxStoreError> {
        conversation_by_id(&self.bindings.conversations, binding, generation, id)
            .await?
            .map(read_conversation)
            .transpose()
    }

    // Proof open — Resolve unknown commit acknowledgements from exact retained equality after ending the caller-owned transaction.
    async fn save_binding_conversation(
        &self,
        binding_revision: u64,
        expected: Option<u64>,
        next: BindingConversation,
    ) -> Result<(), SandboxStoreError> {
        use super::sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome};
        use super::transaction_terminal::GuardedTerminal as _;

        let mut session = self.client.start_session().await.map_err(driver)?;
        start_transaction(&mut session).await.map_err(driver)?;
        if let Err(error) = self
            .bindings
            .fences()
            .write_conversation(binding_revision, expected, &next, &mut session, self)
            .await
        {
            let _ = session.abort_guarded().await;
            return Err(error);
        }
        match commit_transaction(&mut session).await {
            CommitOutcome::Committed => Ok(()),
            CommitOutcome::Retry(error) | CommitOutcome::Failed(error) => Err(driver(error)),
            CommitOutcome::Unknown(_) => {
                // Exact durable equality proves an acknowledged effect without
                // treating a later write as this request's successful commit.
                if self
                    .binding_conversation(&next.binding_id, next.generation, &next.conversation_id)
                    .await?
                    .as_ref()
                    == Some(&next)
                {
                    Ok(())
                } else {
                    Err(SandboxStoreError::Unavailable(
                        "binding conversation commit is unknown".into(),
                    ))
                }
            }
        }
    }

    async fn binding_conversations(
        &self,
        binding: &str,
        generation: u64,
        after: Option<&str>,
        limit: u16,
    ) -> Result<Vec<BindingConversation>, SandboxStoreError> {
        let docs: Vec<Document> = conversation_page(
            &self.bindings.conversations,
            binding,
            generation,
            after,
            limit,
        )
        .await?
        .try_collect()
        .await
        .map_err(driver)?;
        docs.into_iter().map(read_conversation).collect()
    }

    async fn pending_binding_conversations(
        &self,
        after: Option<&str>,
        limit: u16,
    ) -> Result<Vec<BindingConversation>, SandboxStoreError> {
        let page = PendingBindingPage::new(PendingBindingRecords::Conversations, after, limit)?;
        if self
            .empty_discovery
            .empty(
                super::empty_discovery::Kind::Conversations,
                &self.bindings.conversations,
                page.probe_filter().clone(),
            )
            .await
        {
            return Ok(Vec::new());
        }
        let docs: Vec<Document> = page
            .read(&self.bindings.conversations)
            .await?
            .try_collect()
            .await
            .map_err(driver)?;
        let items: Vec<_> = docs
            .into_iter()
            .map(read_conversation)
            .collect::<Result<_, _>>()?;
        self.empty_discovery.observed(
            super::empty_discovery::Kind::Conversations,
            items.is_empty(),
        );
        Ok(items)
    }
}

impl MongoSandboxStore {
    fn binding_key_reader(&self) -> BindingKeyReader<'_> {
        BindingKeyReader::new(
            &self.client,
            &self.bindings.records,
            self.bindings.safety.keys_verified(),
        )
    }
}

#[cfg(test)]
mod access_tests;
#[cfg(test)]
mod custody_tests;
#[cfg(test)]
mod retry_tests;
#[cfg(test)]
mod rotation_tests;

#[cfg(test)]
mod organization_tests;
