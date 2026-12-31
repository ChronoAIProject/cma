//! Versioned segmented log readers and gated atomic publication.
pub(in crate::store) mod active_proof {
    //! Bind certificate storage to the application transaction guard and schema checks.
    use super::source_keys::CmaReadPort;
    use crate::store::sandbox_mongo::MongoSandboxStore;
    use cma_core_store::agent_log_segments::{active_proof::stored, log_store::agent_database};

    pub(super) use cma_core_store::agent_log_segments::active_proof::ActiveProof;
    pub(in crate::store) use cma_core_store::{
        agent_log_segments::active_proof::stored::carry_claim,
        agent_log_storage::ACTIVE_PROOFS as COLLECTION,
    };

    #[path = "prepare_adapter.rs"]
    mod prepare;
    pub(in crate::store) use prepare::{prepare, Transaction};

    impl MongoSandboxStore {
        pub(crate) async fn configure_active_log_proofs(
            mut self,
            enabled: bool,
        ) -> Result<Self, &'static str> {
            let database = agent_database(&self);
            stored::require_ready(
                enabled,
                &database,
                cma_service_auth::mongodb_authority::verify_shared_schema,
                crate::store::migrations::agent_log_active_proofs::inspect(&database),
            )
            .await?;
            self.active_log_proofs = enabled;
            Ok(self)
        }

        #[cfg(test)]
        pub(crate) async fn with_prepared_active_proof_for_test(
            mut self,
            id: &layer2_core::AgentId,
        ) -> Self {
            let db = self.client.database(&self.agents.namespace().db);
            prepare(&self.client, &db, id.as_str()).await.unwrap();
            self.active_log_proofs = true;
            self
        }
    }
}
pub(in crate::store) mod admission;
pub(in crate::store) mod audit {
    //! Bind the shared audit to the application's transaction guard and read accounting.
    use super::{active_proof::Transaction, source_keys::CmaReadPort};
    use cma_core_store::agent_log_segments::audit as shared;
    use layer2_core::sandbox::store::SandboxStoreError;
    use mongodb::{Client, Database};

    // formal: no decision — Supply the application's transaction guard and decoders.
    pub(crate) async fn run_unit(
        client: &Client,
        database: &Database,
        agent: &str,
        audit: &str,
        cancel: bool,
    ) -> Result<String, SandboxStoreError> {
        shared::run_unit::<CmaReadPort>(client, database, agent, audit, cancel, &Transaction).await
    }

    // formal: no decision — Supply the application's transaction guard and decoders.
    pub(crate) async fn install(
        client: &Client,
        database: &Database,
        agent: &str,
        audit: &str,
    ) -> Result<String, SandboxStoreError> {
        shared::install::<CmaReadPort>(client, database, agent, audit, &Transaction).await
    }

    #[cfg(test)]
    pub(in crate::store) mod test_support;
}
pub(in crate::store) mod capture {
    //! Bind captured sources to the application's transactions and scan accounting.
    use super::{
        source_keys::CmaReadPort,
        transaction_scope::{TransactionIdentity, TransactionScope},
    };
    use crate::store::{
        agent_log_telemetry::{Scan, ScanCaller},
        execution_sections::Clock,
        sandbox_mongo::MongoSandboxStore,
    };
    use cma_core_store::agent_log_segments::{
        capture as source, capture_legacy::LegacyScan, preview_budget,
    };
    use futures_util::future::BoxFuture;
    use layer2_core::sandbox::store::SandboxStoreError;
    use mongodb::{bson::Document, ClientSession, Collection};
    use std::future::Future;

    pub(in crate::store) use source::{
        capture, capture_transaction, capture_transaction_row, capture_transaction_segmented_row,
        points, points_transaction, preview, preview_points, stale_turn_segment_bytes, CaptureMode,
        CapturedFormat, PrefetchedSegmentedCapture,
    };

    pub(in crate::store) type CapturedLog = source::CapturedLog<TransactionIdentity>;
    pub(in crate::store) type PreviewBudget = preview_budget::PreviewBudget<CmaReadPort>;
    pub(in crate::store) type PreviewSource = source::PreviewSource<TransactionIdentity>;

    impl source::CaptureStore for MongoSandboxStore {
        type Identity = TransactionIdentity;
        type Scan = Scan;
        const OTHER: ScanCaller = ScanCaller::Other;

        // formal: no decision — Start the accounting of one scan.
        fn begin_scan(caller: ScanCaller) -> Scan {
            Scan::new(caller)
        }
    }

    impl source::CaptureScope for TransactionScope<'_> {
        type Identity = TransactionIdentity;

        // formal: no decision — Return the identity of this exclusive transaction.
        fn identity(&self) -> TransactionIdentity {
            TransactionScope::identity(self)
        }

        // formal: no decision — Compare the capture with this exclusive transaction.
        fn require(&self, identity: &TransactionIdentity) -> Result<(), SandboxStoreError> {
            TransactionScope::require(self, identity)
        }

        // formal: no decision — Return the session of this exclusive transaction.
        fn session(&mut self) -> &mut ClientSession {
            TransactionScope::session(self)
        }

        // formal: no decision — Read one Agent row in this exclusive transaction.
        fn find_agent<'a>(
            &'a mut self,
            agents: &'a Collection<Document>,
            filter: Document,
        ) -> BoxFuture<'a, mongodb::error::Result<Option<Document>>> {
            Box::pin(self.find_one(agents, filter))
        }
    }

    impl<C: Clock> LegacyScan for Scan<C> {
        // formal: no decision — Forward the original timed cursor read through the CMA observer.
        fn observe<'a, F>(&'a mut self, future: F, record_poll: bool) -> BoxFuture<'a, F::Output>
        where
            F: Future + Send + 'a,
        {
            Box::pin(Scan::observe(self, future, record_poll))
        }

        // formal: no decision — Forward the original encoded row size.
        fn document(&mut self, encoded_bytes: usize) {
            Scan::document(self, encoded_bytes);
        }

        // formal: no decision — Forward the completed scan observation.
        fn complete(&mut self) {
            Scan::complete(self);
        }
    }
}
#[cfg(test)]
mod codec_tests;
mod collections {
    use crate::store::sandbox_mongo::MongoSandboxStore;
    use cma_core_store::agent_log_segments::collection_lookup;
    use mongodb::{bson::Document, Collection};

    // formal: core — Forward the name, cached handles and original Agent database. | MongoDB driver | collection_lookup::collection
    pub(super) fn collection(store: &MongoSandboxStore, name: &str) -> Collection<Document> {
        collection_lookup::collection(&store.segment_logs, name, || {
            store.client.database(&store.agents.namespace().db)
        })
    }
}
pub(in crate::store) mod command;
pub(in crate::store) mod command_evidence {
    //! Name the shared command evidence for the existing application callers.
    pub(in crate::store) use cma_core_store::agent_log_segments::command_evidence::{
        read_for_audit, read_source, read_transaction, EvidenceSource, ReadError,
    };

    #[cfg(test)]
    mod points_tests;
}
pub(in crate::store) mod command_worker;
pub(in crate::store) mod conversation;
pub(in crate::store) mod current_publication;
mod telemetry;
pub(in crate::store) mod terminal;
use cma_core_store::agent_log_segments::{corrupt, digest};
pub(in crate::store) mod ordinary;
pub(in crate::store) mod projection {
    //! Name the shared projection readers for the existing application callers.
    use super::{source_keys::CmaReadPort, Head};
    use crate::store::agent_log_integrity::TransactionLogError;
    use layer2_core::sandbox::{Agent, AgentLogProjectionState};
    use mongodb::bson::Document;

    #[cfg(test)]
    pub(super) use cma_core_store::agent_log_segments::evidence::Evidence;
    #[cfg(test)]
    pub(in crate::store) use cma_core_store::agent_log_segments::writer_projection::Projection;
    pub(super) use cma_core_store::agent_log_segments::{
        evidence::identity, projection_output as output,
    };
    pub(in crate::store) use cma_core_store::agent_log_segments::{
        evidence::{plan, read_evidence, EvidenceRecord},
        projection::stored::{evidence, evidence_budgeted, read},
    };

    // formal: no decision — Supply the application's Agent decoder and lag observation.
    pub(super) fn validate_projection(
        row: Document,
        agent: &Agent,
        head: &Head,
    ) -> Result<AgentLogProjectionState, TransactionLogError> {
        cma_core_store::agent_log_segments::projection::validate_projection::<CmaReadPort>(
            row, agent, head,
        )
    }

    #[cfg(test)]
    mod output_tests;
}
mod reads {
    //! Name the shared certified readers for the existing application callers.
    use super::source_keys::CmaReadPort;
    use crate::store::agent_log_integrity::TransactionLogError;
    use mongodb::{bson::Document, ClientSession, Database};

    pub(in crate::store) use cma_core_store::agent_log_segments::reads::{
        certified::{read_head, verify_terminal_seal, visit_range},
        LogRange,
    };
    pub(super) use cma_core_store::agent_log_segments::reads::{
        certified::{read_head_with_prefetched, visit_range_with_agent},
        metadata::PrefetchedHead,
        PrefetchedTail,
    };

    // formal: no decision — Supply the application's Agent decoder on the caller's snapshot.
    pub(in crate::store) async fn retained_turn(
        db: &Database,
        aggregate: &Document,
        turn: u64,
        session: &mut ClientSession,
    ) -> Result<bool, TransactionLogError> {
        cma_core_store::agent_log_segments::reads::retained_turn::<CmaReadPort>(
            db, aggregate, turn, session,
        )
        .await
    }
}
pub(in crate::store) mod retention;
pub(in crate::store) mod schema;
pub(in crate::store) mod source_keys;
pub(crate) mod startup_failure;
pub(crate) mod transaction_scope;
pub(in crate::store) mod writer_admission;
pub(in crate::store) mod writer_bootstrap;
pub(in crate::store) mod writer_commit;
pub(in crate::store) mod writer_control;
pub(in crate::store) mod writer_gate;
pub(in crate::store) use cma_core_store::agent_log_segments::writer_plan;
pub(in crate::store) mod writer_projection;
pub(in crate::store) mod writer_reconcile;

pub(in crate::store) use cma_core_store::agent_log_segments::{
    audit_command, incarnation, incarnation_fields, publication, read_format,
    require_agent_version, valid_digest, validate_identity, Head, Seal, SegmentCollections, AUDITS,
    EVIDENCE, FORMAT, HEADS, MAX_ENTRIES, MAX_SEQUENCE, MIGRATION, PROJECTIONS, PUBLICATIONS,
    READER, SEGMENTS,
};
pub(in crate::store) use reads::{
    read_head, retained_turn, verify_terminal_seal, visit_range, LogRange,
};

impl cma_core_store::agent_log_segments::log_store::SegmentLogStore
    for crate::store::sandbox_mongo::MongoSandboxStore
{
    type Reads = source_keys::CmaReadPort;

    fn client(&self) -> &mongodb::Client {
        &self.client
    }

    fn agents(&self) -> &mongodb::Collection<mongodb::bson::Document> {
        &self.agents
    }

    fn agent_log(&self) -> &mongodb::Collection<mongodb::bson::Document> {
        &self.agent_log
    }

    fn segments(&self) -> &SegmentCollections {
        &self.segment_logs
    }

    fn source_key_index(&self) -> &std::sync::atomic::AtomicBool {
        &self.source_keys_index_verified
    }

    fn active_log_proofs(&self) -> bool {
        self.active_log_proofs
    }
}

pub(in crate::store) const RECOVERY_WORK: &str = "agent_capacity_recovery_work";
pub(in crate::store) const COLLECTIONS: &[&str] = &[
    HEADS,
    SEGMENTS,
    PUBLICATIONS,
    PROJECTIONS,
    EVIDENCE,
    AUDITS,
    writer_gate::COLLECTION,
    writer_admission::COLLECTION,
    RECOVERY_WORK,
];
pub(in crate::store) async fn verify_startup(
    database: &mongodb::Database,
) -> Result<(), layer2_core::StoreError> {
    use crate::store::schema::floor_indexes::{any, Index};
    use layer2_core::StoreError;
    use mongodb::bson::doc;

    // Keep the original migration source byte-identical so deployed receipts
    // remain valid. Only the startup path needs the indexed legacy witness.
    let names = database
        .list_collection_names()
        .await
        .map_err(|error| StoreError::Unavailable(format!("Agent log segment schema: {error}")))?;
    let present = COLLECTIONS
        .iter()
        .filter(|name| names.iter().any(|n| n == **name))
        .count();
    let compatible = if present == 0 {
        !any(
            database,
            "agents",
            doc! {"document_schema_version": 2_i64},
            Index::Versions,
        )
        .await?
    } else {
        present == COLLECTIONS.len() && schema::pending_count(database).await? == 0
    };
    if compatible {
        Ok(())
    } else {
        Err(StoreError::Malformed("Agent log segment DDL is absent, partial or incompatible; run the reviewed additive migration".into()))
    }
}

#[cfg(test)]
pub(in crate::store) mod mongo_tests;

#[cfg(test)]
mod durable_control_fixture;
