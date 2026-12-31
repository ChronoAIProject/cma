//! Versioned segmented log readers and gated atomic publication.
pub(in crate::store) mod active_proof {
    //! Bind certificate storage to the application schema checks.
    use super::source_keys::CmaReadPort;
    use crate::store::sandbox_mongo::MongoSandboxStore;
    use cma_core_store::agent_log_segments::{active_proof::stored, log_store::agent_database};

    #[cfg(test)]
    pub(super) use cma_core_store::agent_log_segments::active_proof::ActiveProof;
    pub(in crate::store) use cma_core_store::{
        agent_log_segments::active_proof::stored::carry_claim,
        agent_log_storage::ACTIVE_PROOFS as COLLECTION,
    };

    #[path = "prepare_adapter.rs"]
    mod prepare;
    pub(in crate::store) use prepare::prepare;

    impl MongoSandboxStore {
        pub(crate) async fn configure_active_log_proofs(
            mut self,
            enabled: bool,
        ) -> Result<Self, &'static str> {
            let database = agent_database(self.logs());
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
    //! Bind the shared audit to the application's read accounting.
    use super::source_keys::CmaReadPort;
    use cma_core_store::agent_log_segments::audit as shared;
    use layer2_core::sandbox::store::SandboxStoreError;
    use mongodb::{Client, Database};

    // formal: no decision — Supply the application's decoders.
    pub(crate) async fn run_unit(
        client: &Client,
        database: &Database,
        agent: &str,
        audit: &str,
        cancel: bool,
    ) -> Result<String, SandboxStoreError> {
        shared::run_unit::<CmaReadPort>(client, database, agent, audit, cancel).await
    }

    // formal: no decision — Supply the application's decoders.
    pub(crate) async fn install(
        client: &Client,
        database: &Database,
        agent: &str,
        audit: &str,
    ) -> Result<String, SandboxStoreError> {
        shared::install::<CmaReadPort>(client, database, agent, audit).await
    }

    #[cfg(test)]
    pub(in crate::store) mod test_support;
}
pub(in crate::store) mod capture {
    //! Name the captured sources of the application's transactions.
    use super::{source_keys::CmaReadPort, transaction_scope::TransactionIdentity};
    use cma_core_store::agent_log_segments::{capture as source, preview_budget};

    pub(in crate::store) use source::{
        capture, capture_transaction, points, points_transaction, stale_turn_segment_bytes,
        CaptureMode, CapturedFormat, PrefetchedSegmentedCapture,
    };

    pub(in crate::store) type CapturedLog = source::CapturedLog<TransactionIdentity>;
    pub(in crate::store) type PreviewBudget = preview_budget::PreviewBudget<CmaReadPort>;
    pub(in crate::store) type PreviewSource = source::PreviewSource<TransactionIdentity>;
}
#[cfg(test)]
mod codec_tests;
#[cfg(test)]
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
pub(in crate::store) mod current_publication {
    //! Name the shared proof of the current publication for the existing application callers.
    pub(in crate::store) use cma_core_store::agent_log_segments::current_publication::capture;
    #[cfg(test)]
    pub(super) use cma_core_store::agent_log_segments::current_publication::INDEX;

    #[cfg(test)]
    mod tests;
}
pub(in crate::store) mod terminal;
use cma_core_store::agent_log_segments::telemetry;
#[cfg(test)]
use cma_core_store::agent_log_segments::{corrupt, digest};
pub(in crate::store) mod ordinary {
    //! Name the shared bounded admission proofs for the existing application callers.
    pub(in crate::store) use cma_core_store::agent_log_segments::ordinary::{
        answer, approval, source, source_with_prefetched, title, PrefetchedSource,
    };
}
pub(in crate::store) mod projection {
    //! Name the shared projection readers for the existing application callers.
    #[cfg(test)]
    pub(in crate::store) use cma_core_store::agent_log_segments::evidence::plan;
    #[cfg(test)]
    pub(in crate::store) use cma_core_store::agent_log_segments::writer_projection::Projection;
    #[cfg(test)]
    pub(super) use cma_core_store::agent_log_segments::{
        evidence::{identity, Evidence},
        projection_output as output, Head,
    };
    pub(in crate::store) use cma_core_store::agent_log_segments::{
        evidence::{read_evidence, EvidenceRecord},
        projection::stored::{evidence, read},
    };

    #[cfg(test)]
    mod output_tests;
}
mod reads {
    //! Name the shared certified readers for the existing application callers.
    use super::source_keys::CmaReadPort;
    use crate::store::agent_log_integrity::TransactionLogError;
    use mongodb::{bson::Document, ClientSession, Database};

    pub(in crate::store) use cma_core_store::agent_log_segments::reads::{
        certified::{read_head, visit_range},
        LogRange,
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
pub(in crate::store) use cma_core_store::agent_log_segments::retention;
pub(in crate::store) mod schema {
    //! Name the shared segment inventory for the existing application callers.
    pub(in crate::store) use cma_core_store::agent_log_segments::schema::{
        apply_next, pending_count, verify,
    };

    #[cfg(test)]
    pub(in crate::store) async fn migrate(
        database: &mongodb::Database,
    ) -> Result<(), layer2_core::StoreError> {
        while apply_next(database).await? {}
        verify(database).await
    }
}
pub(in crate::store) mod source_keys;
pub(crate) mod startup_failure;
pub(crate) mod transaction_scope;
pub(in crate::store) mod writer_admission;
pub(in crate::store) mod writer_bootstrap {
    //! Name the shared staged evidence generation for the existing application callers.
    pub(in crate::store) use cma_core_store::agent_log_segments::writer_bootstrap::{
        stage, BootstrapPlan,
    };
}
pub(in crate::store) mod writer_commit;
pub(in crate::store) mod writer_control {
    //! Name the shared operator control for the existing application command.
    pub(in crate::store) use cma_core_store::agent_log_segments::writer_control::{
        command, execute, Action, Status,
    };
}
pub(in crate::store) mod writer_gate;
pub(in crate::store) use cma_core_store::agent_log_segments::writer_plan;
#[cfg(test)]
mod writer_projection;
pub(in crate::store) mod writer_reconcile {
    //! Name the shared receipt readback for the existing application callers.
    #[cfg(test)]
    pub(in crate::store) use cma_core_store::agent_log_segments::writer_readback::reconcile;
    pub(in crate::store) use cma_core_store::agent_log_segments::{
        writer_readback::{reconcile_scoped, replay, retained},
        writer_reconcile::Outcome,
    };
}

#[cfg(test)]
pub(in crate::store) use cma_core_store::agent_log_segments::RECOVERY_WORK;
pub(in crate::store) use cma_core_store::agent_log_segments::{
    audit_command, incarnation, incarnation_fields, publication, read_format,
    require_agent_version, valid_digest, validate_identity, Head, Seal, SegmentCollections, AUDITS,
    COLLECTIONS, EVIDENCE, HEADS, MIGRATION, PROJECTIONS, PUBLICATIONS, READER, SEGMENTS,
};
#[cfg(test)]
pub(in crate::store) use cma_core_store::agent_log_segments::{FORMAT, MAX_ENTRIES, MAX_SEQUENCE};
pub(in crate::store) use reads::{read_head, retained_turn, visit_range, LogRange};

/// The log handles and settings that the application's store lends to the shared log code.
pub(in crate::store) type StoreLogs<'a> = cma_core_store::agent_log_segments::log_store::AgentLogs<
    'a,
    crate::store::sandbox_mongo::MongoSandboxStore,
    source_keys::CmaReadPort,
>;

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
