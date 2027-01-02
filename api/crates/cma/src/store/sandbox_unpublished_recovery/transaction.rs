use crate::store::agent_log_telemetry::ScanCaller;
use crate::store::agents::read_agent;
use crate::store::mongo_read_telemetry::Read;
use cma_core_store::credit_standing::CreditPreflight;
use cma_core_store::sandbox_storage::executing_home_recovery::rules::{
    recovery_generation_published, recovery_legacy_event_published, recovery_required_generation,
    LegacyPublication,
};
use cma_core_store::sandbox_storage::unpublished_recovery_admission::rules::recovery_clock_source;
use cma_core_store::sandbox_storage::unpublished_recovery_admission::{
    RecoveryEncoding, RecoveryPlacement, RecoveryTarget,
};
use futures_util::TryStreamExt;
use layer2_core::sandbox::store::{SandboxStore, SandboxStoreError};
use layer2_core::sandbox::{
    AgentLogKind, Sandbox, SandboxEvent, SandboxUnpublishedRecoveryRequest,
    SandboxUnpublishedRecoverySnapshot,
};
use layer2_core::SandboxId;
use layer3_adapter::recovery_diagnostics::{Observation, Reason, Stage};
use mongodb::bson::{doc, Timestamp};
use mongodb::options::ReadConcern;
use mongodb::ClientSession;
use sha2::{Digest, Sha256};
use std::future::Future;

use super::super::agent_capacity_recovery::source::{capture_segmented, fence_agent};
use super::super::agent_log_integrity::{
    scan_complete_log_with_policy, IntegrityFailurePolicy, TransactionLogError,
};
use super::super::sandbox_events::{
    append_in_transaction, reconcile_event_with_snapshot_session, validate_in_transaction,
    TransactionEventError,
};
use super::super::sandbox_mongo::{signed, unsigned, MongoSandboxStore, DOCUMENT_SCHEMA_VERSION};
use super::super::sandboxes::read_sandbox;
use super::super::workspaces::read_workspace;
use cma_core_store::lifecycle_execution::agents::LifecycleLoadError;

mod reopen;
mod scoped;
pub(in crate::store) use scoped::NativeFacts;
pub(super) use scoped::{apply_scoped, load_retained_scoped, load_scoped};

#[derive(Debug)]
pub(in crate::store) enum ApplyError {
    Domain(SandboxStoreError),
    Driver(mongodb::error::Error),
}

impl ApplyError {
    pub(in crate::store) fn domain(self) -> SandboxStoreError {
        match self {
            Self::Domain(error) => error,
            Self::Driver(error) => SandboxStoreError::Unavailable(error.to_string()),
        }
    }
}

impl From<cma_core_store::sandbox_transactions::ApplyError> for ApplyError {
    fn from(error: cma_core_store::sandbox_transactions::ApplyError) -> Self {
        use cma_core_store::sandbox_transactions::ApplyError as CoreError;
        match error {
            CoreError::Domain(error) => Self::Domain(error),
            CoreError::Driver(error) => Self::Driver(error),
        }
    }
}

impl From<LifecycleLoadError> for ApplyError {
    fn from(error: LifecycleLoadError) -> Self {
        match error {
            LifecycleLoadError::Domain(error) => Self::Domain(error),
            LifecycleLoadError::Driver(error) => Self::Driver(error),
        }
    }
}
impl From<TransactionLogError> for ApplyError {
    fn from(error: TransactionLogError) -> Self {
        match error {
            TransactionLogError::Domain(error) => Self::Domain(error),
            TransactionLogError::Driver(error) => Self::Driver(error),
        }
    }
}
impl From<TransactionEventError> for ApplyError {
    fn from(error: TransactionEventError) -> Self {
        match error {
            TransactionEventError::Domain(error) => Self::Domain(error),
            TransactionEventError::Driver(error) => Self::Driver(error),
        }
    }
}

const RECOVERY_ENCODING: RecoveryEncoding = RecoveryEncoding {
    rows: super::super::sandboxes::SCHEMA,
    query: crate::store::work_schema::query,
    replacement: crate::store::work_lease_update::replacement,
    target: recovery_target,
};

fn recovery_target(
    target: RecoveryTarget<'_>,
) -> Result<mongodb::bson::Document, mongodb::bson::error::Error> {
    mongodb::bson::serialize_to_document(
        &crate::store::sandbox_transactions::atomic_update::ImageUpdateTarget {
            request_id: target.operation.op_id.clone(),
            operation_id: target.operation.op_id.clone(),
            origin_fence: target.operation.originating_fence(),
            target_image: target.target_image.to_owned(),
            original: target.original.clone(),
            generation: target.generation,
        },
    )
}

/// The member that owns the shard now, and the server time its lease starts at.
// formal: blocked — Read the server clock only when a current routing snapshot names an owner for this Sandbox shard. | Routing snapshot and MongoDB clock | Core Store decision: sandbox_storage::unpublished_recovery_admission::rules::recovery_clock_source. Missing routing, a stale snapshot and an unowned shard produce the same unavailable detail. The clock error stays in its domain error. | store::sandbox_unpublished_recovery::transaction::placement_tests::a_recovery_clock_requires_current_shard_custody
async fn recovery_placement(
    store: &MongoSandboxStore,
    parent: &Sandbox,
    read_clock: impl Future<Output = Result<i64, SandboxStoreError>>,
) -> Result<RecoveryPlacement, ApplyError> {
    let shard = layer2_core::sandbox_shard_id(parent.id.as_str());
    let owner = store
        .sandbox_admission_routing()
        .and_then(|routing| routing.snapshot(tokio::time::Instant::now()))
        .and_then(|view| {
            view.owner_of(shard)
                .map(|member| member.instance_id.clone())
        });
    let Some((shard, member)) = recovery_clock_source(shard, owner) else {
        return Err(ApplyError::Domain(SandboxStoreError::Unavailable(
            "Sandbox recovery placement is unavailable".into(),
        )));
    };
    let now_ms = read_clock.await.map_err(ApplyError::Domain)?;
    Ok(RecoveryPlacement {
        shard,
        member,
        now_ms,
    })
}

#[cfg(test)]
mod placement_tests {
    use super::*;
    use crate::agent_manager::shard_router::DispatchRouting;
    use crate::store::agent_access_tools::fixtures::sandbox;
    use layer2_core::agent_ownership::{
        ConfirmedMembership, Member, Membership, MembershipUpdate, PROTOCOL_VERSION,
    };
    use std::time::Duration;
    use tokio::time::Instant;

    #[tokio::test(start_paused = true)]
    async fn a_recovery_clock_requires_current_shard_custody() {
        let client = mongodb::Client::with_uri_str("mongodb://127.0.0.1:1/?directConnection=true")
            .await
            .unwrap();
        let parent = sandbox("recovery-placement");
        let shard = layer2_core::sandbox_shard_id(parent.id.as_str());
        let store = MongoSandboxStore::audit_handles(&client, "recovery_placement");
        let clock = async || -> Result<i64, SandboxStoreError> {
            panic!("a refusal must leave the server clock unpolled")
        };
        let refused = |error| {
            assert!(matches!(
                error,
                Err(ApplyError::Domain(SandboxStoreError::Unavailable(detail)))
                    if detail == "Sandbox recovery placement is unavailable"
            ));
        };
        refused(recovery_placement(&store, &parent, clock()).await);

        let (router, dispatch) = DispatchRouting::fixture_router("placement-member");
        let publish = |sequence, members| {
            let now = Instant::now();
            router
                .replace_membership(
                    &MembershipUpdate::Confirmed(ConfirmedMembership {
                        sequence,
                        routing_generation: sequence,
                        membership: Membership { now_ms: 0, members },
                        sample_started_at: now,
                        valid_until: now + Duration::from_secs(1),
                    }),
                    now,
                )
                .unwrap();
        };
        publish(1, Vec::new());
        let unowned = dispatch.snapshot(Instant::now()).unwrap();
        assert!(unowned.owner_of(shard).is_none());
        store
            .install_sandbox_admission_routing(dispatch.clone())
            .unwrap();
        refused(recovery_placement(&store, &parent, clock()).await);

        publish(
            2,
            vec![Member {
                instance_id: "placement-member".into(),
                protocol: PROTOCOL_VERSION,
                relay_address: "http://example.invalid".into(),
                expires_at_ms: 10_000,
                draining: false,
                owned_agents: 0,
                max_owned_agents: 1,
            }],
        );
        let placement = recovery_placement(&store, &parent, async { Ok(37) })
            .await
            .unwrap();
        assert_eq!(
            (placement.shard, placement.member.as_str(), placement.now_ms),
            (shard, "placement-member", 37)
        );
        let error = recovery_placement(&store, &parent, async {
            Err(SandboxStoreError::Corrupt("fixture clock".into()))
        })
        .await;
        assert!(
            matches!(error, Err(ApplyError::Domain(SandboxStoreError::Corrupt(detail))) if detail == "fixture clock")
        );

        tokio::time::advance(Duration::from_secs(1)).await;
        assert!(dispatch.snapshot(Instant::now()).is_none());
        refused(recovery_placement(&store, &parent, clock()).await);
    }
}

pub(super) struct Receipt {
    pub sandbox: Sandbox,
    event: SandboxEvent,
}

pub(super) async fn load(
    store: &MongoSandboxStore,
    id: &SandboxId,
    session: &mut ClientSession,
) -> Result<(SandboxUnpublishedRecoverySnapshot, u64), ApplyError> {
    load_with_sources(store, id, session, None).await
}

pub(in crate::store) async fn load_reopen_with_sources(
    store: &MongoSandboxStore,
    id: &SandboxId,
    session: &mut ClientSession,
    sources: Option<&NativeFacts>,
    policy: IntegrityFailurePolicy,
) -> Result<(SandboxUnpublishedRecoverySnapshot, u64, String), ApplyError> {
    load_for_inspection(store, id, session, true, true, sources, policy).await
}

pub(in crate::store) async fn load_suspended_reopen_with_sources(
    store: &MongoSandboxStore,
    id: &SandboxId,
    session: &mut ClientSession,
    sources: &NativeFacts,
    policy: IntegrityFailurePolicy,
) -> Result<(SandboxUnpublishedRecoverySnapshot, u64, String), ApplyError> {
    load_for_inspection(store, id, session, false, true, Some(sources), policy).await
}

pub(super) async fn load_retained(
    store: &MongoSandboxStore,
    id: &SandboxId,
    session: &mut ClientSession,
) -> Result<layer2_core::sandbox::RetainedRecoverySnapshot, ApplyError> {
    load_retained_with_sources(store, id, session, None).await
}

async fn load_retained_with_sources(
    store: &MongoSandboxStore,
    id: &SandboxId,
    session: &mut ClientSession,
    sources: Option<&scoped::NativeFacts>,
) -> Result<layer2_core::sandbox::RetainedRecoverySnapshot, ApplyError> {
    let (snapshot, last_seq, _) = load_for_inspection(
        store,
        id,
        session,
        false,
        false,
        sources,
        IntegrityFailurePolicy::ReportOnly,
    )
    .await?;
    validate_in_transaction(store, id, last_seq, session).await?;
    Ok(layer2_core::sandbox::RetainedRecoverySnapshot {
        sandbox: snapshot.sandbox,
        agents: snapshot.agents,
        workspaces: snapshot.workspaces,
    })
}

async fn load_with_sources(
    store: &MongoSandboxStore,
    id: &SandboxId,
    session: &mut ClientSession,
    sources: Option<&scoped::NativeFacts>,
) -> Result<(SandboxUnpublishedRecoverySnapshot, u64), ApplyError> {
    load_for_inspection(
        store,
        id,
        session,
        true,
        false,
        sources,
        IntegrityFailurePolicy::Quarantine,
    )
    .await
    .map(|(snapshot, seq, _)| (snapshot, seq))
}

async fn load_for_inspection(
    store: &MongoSandboxStore,
    id: &SandboxId,
    session: &mut ClientSession,
    require_unpublished: bool,
    require_reopen: bool,
    sources: Option<&scoped::NativeFacts>,
    policy: IntegrityFailurePolicy,
) -> Result<(SandboxUnpublishedRecoverySnapshot, u64, String), ApplyError> {
    let document = store
        .sandboxes
        .find_one(doc! { "_id": id.as_str() })
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?
        .ok_or(ApplyError::Domain(SandboxStoreError::NotFound))?;
    let sandbox = read_sandbox(&document).map_err(ApplyError::Domain)?;
    let last_seq = document
        .get_i64("last_seq")
        .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string())))?;
    let last_seq = unsigned(last_seq, "recovery event sequence")
        .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error)))?;
    let agents = match sources {
        Some(sources) => sources.agents.clone(),
        None => {
            store
                .core()
                .load_sandbox_agents(id, session, Read::find, read_agent)
                .await?
        }
    };
    let generation = recovery_required_generation(
        require_unpublished,
        sandbox
            .unpublished_recovery_binding()
            .and_then(|binding| binding.provision_generation),
    )
    .map_err(|_| ApplyError::Domain(SandboxStoreError::Conflict))?;
    let mut history_digest = Sha256::new();
    for agent in &agents {
        let mut observation = Observation::new(Stage::PublicationLog);
        let facts = match sources
            .map(|sources| sources.for_agent(agent))
            .transpose()?
            .flatten()
        {
            Some(facts) => Some(facts),
            None => match capture_segmented(store.logs(), agent, session).await {
                Ok(source) => source.map(|source| {
                    (
                        source.max_opened_generation(),
                        source.max_retired_generation(),
                    )
                }),
                Err(error) => {
                    observation.finish(match &error {
                        TransactionLogError::Driver(_)
                        | TransactionLogError::Domain(SandboxStoreError::Unavailable(_)) => {
                            Reason::Unavailable
                        }
                        _ => Reason::CorruptHistory,
                    });
                    return Err(error.into());
                }
            },
        };
        if let Some((opened, retired)) = facts {
            if require_reopen {
                let proof = sources
                    .ok_or(ApplyError::Domain(SandboxStoreError::Conflict))?
                    .reopen_proof(agent)?;
                // Preserve the original-event digest for legacy Agents. New
                // format histories bind their certified prefix and active leaves.
                history_digest.update((proof.len() as u64).to_be_bytes());
                history_digest.update(proof);
            }
            if recovery_generation_published(require_unpublished, generation, opened, retired) {
                observation.finish(Reason::PublishedGeneration);
                return Err(ApplyError::Domain(SandboxStoreError::InvalidTransaction(
                    "runtime generation was already published",
                )));
            }
            observation.finish(Reason::Success);
            continue;
        }
        let mut published = false;
        // Only legacy reopen validation retains the entire log. Bound the
        // two full walks here, without holding slots during native checks or
        // transaction settlement for other sandboxes.
        static LEGACY_REOPEN_LOGS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);
        let _retained_log = if require_reopen {
            Some(
                LEGACY_REOPEN_LOGS
                    .acquire()
                    .await
                    .expect("legacy log semaphore stays open"),
            )
        } else {
            None
        };
        let mut entries = Vec::new();
        let result = if require_unpublished || require_reopen {
            scan_complete_log_with_policy(
                ScanCaller::RecoveryProof,
                store,
                &agent.id,
                agent.conversation.last_seq,
                session,
                policy,
                |entry| {
                    let publication = match &entry.kind {
                        AgentLogKind::ConversationOpened {
                            runtime_generation, ..
                        } => LegacyPublication::Opened(*runtime_generation),
                        AgentLogKind::RuntimeGenerationRetired {
                            runtime_generation, ..
                        } => LegacyPublication::Retired(*runtime_generation),
                        _ => LegacyPublication::Other,
                    };
                    if require_unpublished
                        && recovery_legacy_event_published(generation, publication)
                    {
                        published = true;
                        return Err(SandboxStoreError::InvalidTransaction(
                            "runtime generation was already published",
                        ));
                    }
                    if require_reopen {
                        let bytes = serde_json::to_vec(&entry).map_err(|_| {
                            SandboxStoreError::Corrupt("recovery history encoding failed".into())
                        })?;
                        history_digest.update((bytes.len() as u64).to_be_bytes());
                        history_digest.update(bytes);
                        entries.push(entry);
                    }
                    Ok(())
                },
            )
            .await
        } else {
            // Assessment is available before consent and even with admission
            // disabled. Existing quarantine is a refusal, never a reason to write.
            super::super::agent_log_integrity::read::scan_complete_log_with_session(
                ScanCaller::RecoveryProof,
                store.logs(),
                agent,
                session,
            )
            .await
        };
        observation.finish(match &result {
            Ok(_) => Reason::Success,
            Err(TransactionLogError::Driver(_)) => Reason::Unavailable,
            Err(_) if published => Reason::PublishedGeneration,
            Err(_) => Reason::CorruptHistory,
        });
        let summary = result?;
        if require_reopen {
            use super::super::agent_log_integrity::{
                audit_checkpoint, ensure_reopen_capacity, SemanticCheckpoint,
            };
            // Audit before refusal so a disproved trusted checkpoint is revoked.
            if policy == IntegrityFailurePolicy::Quarantine {
                audit_checkpoint(store.logs(), agent, &entries, session).await?;
            }
            SemanticCheckpoint::validate_retained_semantics(agent, &entries)
                .map_err(ApplyError::Domain)?;
            ensure_reopen_capacity(&summary).map_err(ApplyError::Domain)?;
        }
    }
    let workspaces = if let Some(sources) = sources {
        sources.workspaces.clone()
    } else {
        let mut cursor = store
            .workspaces
            .find(doc! { "sandbox_id": id.as_str() })
            .sort(doc! { "_id": 1 })
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?;
        let mut workspaces = Vec::new();
        while let Some(document) = cursor
            .stream(&mut *session)
            .try_next()
            .await
            .map_err(ApplyError::Driver)?
        {
            workspaces.push(read_workspace(&document).map_err(ApplyError::Domain)?);
        }
        workspaces
    };
    Ok((
        SandboxUnpublishedRecoverySnapshot {
            sandbox,
            agents,
            workspaces,
        },
        last_seq,
        format!("{:x}", history_digest.finalize()),
    ))
}

pub(super) async fn apply(
    store: &MongoSandboxStore,
    request: &SandboxUnpublishedRecoveryRequest,
    credit: Option<&CreditPreflight>,
    session: &mut ClientSession,
) -> Result<Receipt, ApplyError> {
    apply_with_sources(store, request, credit, session, None).await
}

async fn apply_with_sources(
    store: &MongoSandboxStore,
    request: &SandboxUnpublishedRecoveryRequest,
    credit: Option<&CreditPreflight>,
    session: &mut ClientSession,
    sources: Option<&scoped::NativeFacts>,
) -> Result<Receipt, ApplyError> {
    let (current, last_seq) =
        load_with_sources(store, &request.snapshot.sandbox.id, session, sources).await?;
    if current != request.snapshot {
        return Err(ApplyError::Domain(SandboxStoreError::Conflict));
    }
    store
        .check_fresh_runtime_credit(session, &current.sandbox, credit)
        .await
        .map_err(ApplyError::Driver)?
        .map_err(ApplyError::Domain)?;
    // A failed pause can retain a recoverable runtime binding after losing its
    // pause operation. Recovery starts a new runtime commitment, so discovery
    // or an earlier sweep result cannot authorize it under a current stop.
    // This recovers an already-admitted runtime, so operator STOP permits
    // continuation while the spend gate still applies to the new liability.
    crate::store::budget::require_open(
        store,
        crate::store::budget::now_seconds(),
        layer2_core::admission::AdmissionCause::Continuation,
        session,
    )
    .await
    .map_err(|error| match error {
        crate::store::agent_conversation_store::ApplyError::Domain(error) => {
            ApplyError::Domain(error)
        }
        crate::store::agent_conversation_store::ApplyError::Driver(error) => {
            ApplyError::Driver(error)
        }
    })?;
    if let Some(release) = &request.released_runtime {
        let (lane, _) = store
            .managed_runtime_for_release(&current.sandbox, release)
            .filter(|(_, image)| *image == request.target_runtime_version)
            .ok_or(ApplyError::Domain(SandboxStoreError::Conflict))?;
        store
            .fence_released_admission(release, lane, session)
            .await
            .map_err(ApplyError::Domain)?;
    }
    validate_in_transaction(store, &current.sandbox.id, last_seq, session).await?;
    // Actual writes to every child serialize native proof with dispatch, cleanup,
    // Workspace setup and lifecycle publication. Preserve every child byte.
    for agent in &current.agents {
        fence_agent(store.logs(), agent, "sandbox_recovery_fence", session).await?;
    }
    for workspace in &current.workspaces {
        let result = store.workspaces.update_one(crate::store::work_schema::query(doc! {
            "_id": workspace.id.as_str(), "sandbox_id": current.sandbox.id.as_str(),
            "document_schema_version": DOCUMENT_SCHEMA_VERSION,
            "revision": signed(workspace.revision, "recovery Workspace revision").map_err(corrupt)?,
        }), doc! { "$inc": { "sandbox_recovery_fence": 1_i64 } })
            .session(&mut *session).await.map_err(ApplyError::Driver)?;
        if result.matched_count != 1 {
            return Err(ApplyError::Domain(SandboxStoreError::Conflict));
        }
    }
    let placement = recovery_placement(store, &current.sandbox, async {
        store
            .sandbox_phases(current.sandbox.status.as_str())
            .server_time_ms()
            .await
    })
    .await?;
    let mutation = store
        .core()
        .admit_unpublished_recovery(
            &current,
            request,
            last_seq,
            placement,
            RECOVERY_ENCODING,
            session,
        )
        .await?;
    crate::store::sandbox_usage::save::record_saved(
        store,
        session,
        &mutation.sandbox,
        current.sandbox.revision,
    )
    .await?;
    let event = append_in_transaction(
        store,
        session,
        &current.sandbox.id,
        request.requested_at.clone(),
        mutation.event,
    )
    .await?;
    Ok(Receipt {
        sandbox: mutation.sandbox,
        event,
    })
}

pub(super) async fn reconcile(
    store: &MongoSandboxStore,
    receipt: &Receipt,
    time: Timestamp,
) -> Result<bool, SandboxStoreError> {
    let mut session = store
        .client
        .start_session()
        .snapshot(true)
        .snapshot_time(time)
        .await
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
    let current = store
        .sandboxes
        .find_one(doc! { "_id": receipt.sandbox.id.as_str() })
        .read_concern(ReadConcern::snapshot())
        .session(&mut session)
        .await
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
        .as_ref()
        .map(read_sandbox)
        .transpose()?;
    if !crate::store::work_lease_update::sandbox_matches(current.as_ref(), &receipt.sandbox) {
        return Ok(false);
    }
    Ok(
        reconcile_event_with_snapshot_session(store, &receipt.event, &mut session)
            .await?
            .is_some(),
    )
}

fn corrupt(error: String) -> ApplyError {
    ApplyError::Domain(SandboxStoreError::Corrupt(error))
}
