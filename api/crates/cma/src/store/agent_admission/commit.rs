//! Catalogue and snapshot admissions share the current transaction and replay protocol.
use super::*;
use crate::store::agent_log_segments::admission::AgentAdmissionCredit;
use cma_core_store::credit_standing::CreditPreflight;

use crate::store::transaction_terminal::GuardedTerminal as _;
use mongodb::error::UNKNOWN_TRANSACTION_COMMIT_RESULT;
use tracing::Instrument as _;

impl MongoSandboxStore {
    async fn agent_credit_preflight(
        &self,
        admission: &AgentAdmission,
    ) -> mongodb::error::Result<Option<CreditPreflight>> {
        if self.credit_standing().is_none() {
            return Ok(None);
        }
        let Some(row) = self
            .workspaces
            .find_one(mongodb::bson::doc! { "_id": admission.workspace_id.as_str() })
            .await?
        else {
            return Ok(None);
        };
        let workspace = crate::store::workspaces::read_workspace(&row)
            .map_err(mongodb::error::Error::custom)?;
        self.credit_preflight_for_sandbox(&workspace.sandbox_id)
            .await
    }

    pub(super) fn admit_agent_with_reuse(
        &self,
        admission: AgentAdmission,
        reuse_existing: bool,
        catalogue: bool,
        initiation: Option<layer2_core::trigger_domain::LaunchInitiation>,
    ) -> impl std::future::Future<Output = Result<AgentAdmissionResult, SandboxStoreError>> + '_
    {
        Box::pin(self.admit_agent_with_reuse_inner(
            admission,
            reuse_existing,
            catalogue,
            initiation,
            None,
        ))
    }

    pub(super) fn admit_claimed_agent(
        &self,
        admission: AgentAdmission,
        token: String,
    ) -> impl std::future::Future<Output = Result<AgentAdmissionResult, SandboxStoreError>> + '_
    {
        Box::pin(self.admit_agent_with_reuse_inner(admission, false, true, None, Some(token)))
    }

    async fn admit_agent_with_reuse_inner(
        &self,
        admission: AgentAdmission,
        reuse_existing: bool,
        catalogue: bool,
        initiation: Option<layer2_core::trigger_domain::LaunchInitiation>,
        lifecycle_token: Option<String>,
    ) -> Result<AgentAdmissionResult, SandboxStoreError> {
        let span = tracing::debug_span!("agent_admission");
        let trigger_initiation = initiation.is_some();
        let result = self
            .commit_agent_admission(
                admission,
                reuse_existing,
                catalogue,
                initiation,
                lifecycle_token,
            )
            .instrument(span.clone())
            .await;
        let outcome = match &result {
            Ok(AgentAdmissionResult::Created(_)) => "created",
            Ok(AgentAdmissionResult::Existing(_)) => "existing",
            Err(SandboxStoreError::FirstMessageAttributionInvalid) => "refused",
            Err(_) => "unconfirmed",
        };
        tracing::debug!(parent: &span, outcome, "Agent admission transaction finished");
        let result = result?;
        // No work or authority travels in this hint; the scheduler discovers and claims.
        self.notify_agent_admitted(&result.creation().agent.sandbox_id);
        if trigger_initiation {
            self.notify_agent_command_admitted_for_sandbox(&result.creation().agent.sandbox_id);
        }
        Ok(result)
    }

    fn commit_agent_admission(
        &self,
        admission: AgentAdmission,
        reuse_existing: bool,
        catalogue: bool,
        initiation: Option<layer2_core::trigger_domain::LaunchInitiation>,
        lifecycle_token: Option<String>,
    ) -> impl std::future::Future<Output = Result<AgentAdmissionResult, SandboxStoreError>> + '_
    {
        Box::pin(self.commit_agent_admission_inner(
            admission,
            reuse_existing,
            catalogue,
            initiation,
            lifecycle_token,
        ))
    }

    async fn commit_agent_admission_inner(
        &self,
        admission: AgentAdmission,
        reuse_existing: bool,
        catalogue: bool,
        initiation: Option<layer2_core::trigger_domain::LaunchInitiation>,
        lifecycle_token: Option<String>,
    ) -> Result<AgentAdmissionResult, SandboxStoreError> {
        let credit = self.agent_credit_preflight(&admission).await.ok().flatten();
        let mut last_transient = None;
        let mut retries = retry::AdmissionRetries::new();
        while retries.next().await {
            let mut session = match self.client.start_session().await {
                Ok(session) => session,
                Err(error) if is_transient(&error) => {
                    last_transient = Some(error.to_string());
                    continue;
                }
                Err(error) => return Err(SandboxStoreError::Unavailable(error.to_string())),
            };
            let mut scope = match TransactionScope::start(&mut session).await {
                Ok(scope) => scope,
                Err(error) => {
                    if is_transient(&error) {
                        last_transient = Some(error.to_string());
                        continue;
                    }
                    return Err(SandboxStoreError::Unavailable(error.to_string()));
                }
            };
            let applied = Box::pin(apply_catalogue(
                self,
                &admission,
                reuse_existing,
                catalogue,
                initiation.as_ref(),
                lifecycle_token.as_deref(),
                AgentAdmissionCredit::Check(credit.as_ref()),
                &mut scope,
            ))
            .await;
            let session = scope.release();
            let receipt = match applied {
                Ok(AdmissionReceipt::Existing(creation)) => {
                    match commit_transaction(session).await {
                        CommitOutcome::Committed => {
                            return Ok(AgentAdmissionResult::Existing(*creation));
                        }
                        CommitOutcome::Retry(error) => {
                            last_transient = Some(error.to_string());
                            continue;
                        }
                        CommitOutcome::Unknown(_) => {
                            // Never re-run an admission whose commit may have applied.
                            return Box::pin(
                                super::super::agent_admission_records::reconcile_existing(
                                    self,
                                    &admission,
                                    *creation,
                                    session.operation_time(),
                                ),
                            )
                            .await;
                        }
                        CommitOutcome::Failed(error) => {
                            return Err(SandboxStoreError::Unavailable(error.to_string()));
                        }
                    }
                }
                Ok(AdmissionReceipt::Reused(receipt)) => match commit_transaction(session).await {
                    CommitOutcome::Committed => {
                        return Ok(AgentAdmissionResult::Existing(receipt.creation))
                    }
                    CommitOutcome::Retry(error) => {
                        last_transient = Some(error.to_string());
                        continue;
                    }
                    CommitOutcome::Unknown(_) => {
                        return Box::pin(reuse_reconciliation::after_unknown(
                            self,
                            &admission,
                            receipt,
                            session.operation_time(),
                        ))
                        .await;
                    }
                    CommitOutcome::Failed(error) => {
                        return Err(SandboxStoreError::Unavailable(error.to_string()))
                    }
                },
                Ok(AdmissionReceipt::Created(receipt)) => receipt,
                Err(ApplyError::Domain(error)) => {
                    let _ = session.abort_guarded().await;
                    return Err(error);
                }
                Err(ApplyError::AgentDuplicate) => {
                    let replay_time = session.operation_time();
                    let _ = session.abort_guarded().await;
                    let replay_time = replay_time.ok_or_else(|| {
                        SandboxStoreError::Unavailable(
                            "agent admission duplicate replay has no Mongo operation time".into(),
                        )
                    })?;
                    let store = self.clone();
                    return wait_for_reconciliation(
                        "agent admission duplicate replay",
                        async move {
                            Box::pin(replay_after_duplicate(&store, &admission, replay_time))
                                .await?
                                .ok_or(SandboxStoreError::Duplicate)
                        },
                    )
                    .await
                    .map_err(SandboxStoreError::Unavailable)?;
                }
                Err(ApplyError::Driver(error))
                    if error.contains_label(UNKNOWN_TRANSACTION_COMMIT_RESULT) =>
                {
                    let _ = session.abort_guarded().await;
                    return Err(SandboxStoreError::Unavailable(
                        "Agent admission transaction outcome is unavailable".into(),
                    ));
                }
                Err(ApplyError::Driver(error)) if is_transient(&error) => {
                    let _ = session.abort_guarded().await;
                    last_transient = Some(error.to_string());
                    continue;
                }
                Err(ApplyError::Driver(error)) => {
                    let _ = session.abort_guarded().await;
                    return Err(SandboxStoreError::Unavailable(error.to_string()));
                }
            };
            match commit_transaction(session).await {
                CommitOutcome::Committed => {
                    return Ok(AgentAdmissionResult::Created(receipt.creation));
                }
                CommitOutcome::Retry(error) => last_transient = Some(error.to_string()),
                CommitOutcome::Unknown(error) => {
                    let reconciliation_time = session.operation_time();
                    let commit_error = error.to_string();
                    let unresolved_error = commit_error.clone();
                    let store = self.clone();
                    return wait_for_reconciliation("agent admission commit", async move {
                        let confirmed =
                            Box::pin(reconcile_created(&store, &receipt, reconciliation_time))
                                .await?;
                        if confirmed {
                            Ok(AgentAdmissionResult::Created(receipt.creation))
                        } else {
                            Err(SandboxStoreError::Unavailable(format!(
                                "agent admission commit remained unknown: {unresolved_error}"
                            )))
                        }
                    })
                    .await
                    .map_err(|deadline| {
                        SandboxStoreError::Unavailable(format!(
                            "{deadline}; ambiguous commit: {commit_error}"
                        ))
                    })?;
                }
                CommitOutcome::Failed(error) => {
                    return Err(SandboxStoreError::Unavailable(error.to_string()));
                }
            }
        }
        Err(SandboxStoreError::Unavailable(format!(
            "agent admission transaction exhausted its retry budget: {}",
            last_transient.unwrap_or_else(|| "no driver result".into())
        )))
    }
}

#[cfg(test)]
pub(super) async fn assert_startup_admission_custody(
    store: &MongoSandboxStore,
    admission: &AgentAdmission,
) {
    use layer2_core::sandbox::agent_io::{AgentCommandWorkerStore, CommandClaimRequest};
    let now = std::time::SystemTime::now();
    assert!(store
        .claim_next_command(CommandClaimRequest {
            agent_id: admission.agent_id.clone(),
            holder: "fixture-command-worker".into(),
            now: layer2_core::rfc3339_at(now),
            expires_at: layer2_core::rfc3339_at(now + std::time::Duration::from_secs(5)),
        })
        .await
        .unwrap()
        .is_none());
    assert_created_snapshot_reconciliation(store, admission).await;
}

#[cfg(test)]
async fn assert_created_snapshot_reconciliation(
    store: &MongoSandboxStore,
    initial: &AgentAdmission,
) {
    use crate::store::agent_log_segments::{
        publication, schema, transaction_scope::TransactionScope, writer_gate,
    };
    use layer2_core::sandbox::store::{AgentLogPublicationIdentity, AgentLogStore, AgentStore};
    let mut admission = initial.clone();
    admission.creation_key.push_str("-snapshot");
    admission.agent_id = layer2_core::AgentId::generate();
    admission.worktree_id = layer2_core::WorktreeId::generate();
    admission.first_message = None;
    let mut session = store.client.start_session().await.unwrap();
    let mut scope = TransactionScope::start(&mut session).await.unwrap();
    let mut receipt =
        match Box::pin(apply_admission(store, &admission, false, None, &mut scope)).await {
            Ok(AdmissionReceipt::Created(receipt)) => receipt,
            _ => panic!("fresh snapshot fixture was not admitted"),
        };
    scope.release().commit_transaction().await.unwrap();
    let committed_at = session.operation_time().unwrap();
    for at in [None, Some(committed_at)] {
        assert!(reconcile_created(store, &receipt, at).await.unwrap());
    }
    let filter = doc! {"_id": admission.agent_id.as_str()};
    let database = store.client.database(&store.agents.namespace().db);
    schema::migrate(&database).await.unwrap();
    crate::store::migrations::agent_log_source_keys::prepare_for_test(&database).await;
    let mut gate = store.client.start_session().await.unwrap();
    crate::store::sandbox_mongo::start_transaction(&mut gate)
        .await
        .unwrap();
    assert!(writer_gate::replace(
        &database,
        writer_gate::GateName::Segments,
        0,
        writer_gate::Policy {
            enabled: true,
            agents: vec![admission.agent_id.to_string()],
            ..Default::default()
        },
        &mut gate
    )
    .await
    .is_ok());
    gate.commit_transaction().await.unwrap();
    let kind = layer2_core::sandbox::AgentLogKind::ModeChanged {
        mode: "code".into(),
    };
    store
        .append_agent_log_keyed(
            &admission.agent_id,
            &AgentLogPublicationIdentity {
                key: "created-snapshot-adoption".into(),
                fingerprint: publication::request_digest(&kind)
                    .unwrap()
                    .bytes
                    .try_into()
                    .unwrap(),
                appended_at: admission.event_at.clone(),
            },
            kind,
        )
        .await
        .unwrap();
    // The segmented fixture uses the aggregate at the time its history was adopted.
    receipt.creation.agent = store.get_agent(&admission.agent_id).await.unwrap().unwrap();
    let before = store
        .agents
        .find_one(filter.clone())
        .session(&mut session)
        .await
        .unwrap()
        .unwrap();
    assert!(crate::store::agent_log_segments::read_format(&before)
        .unwrap()
        .is_some());
    for at in [None, session.operation_time()] {
        assert!(reconcile_created(store, &receipt, at).await.unwrap());
    }
    let event = &receipt.agent_event;
    let event_id = format!("{}:{:020}", event.sandbox_id, event.seq);
    let removed = store
        .sandbox_events
        .delete_one(doc! {"_id": event_id})
        .session(&mut session)
        .await
        .unwrap();
    assert_eq!(removed.deleted_count, 1);
    for at in [None, session.operation_time()] {
        assert!(!reconcile_created(store, &receipt, at).await.unwrap());
    }
    assert_eq!(store.agents.find_one(filter).await.unwrap(), Some(before));
}

#[cfg(test)]
pub(super) fn attach_startup_fixture_home(sandbox: &mut layer2_core::sandbox::Sandbox) {
    let mut home = layer2_core::sandbox::SandboxHome::reserve(
        &sandbox.id,
        layer3_adapter::HomeVolumePolicy {
            mode: Default::default(),
            storage_class: "fixture-storage".into(),
            capacity_gib: 1,
            template_name: "fixture-template".into(),
            template_generation: "fixture-generation".into(),
        },
    )
    .unwrap();
    home.bind(layer3_adapter::HomeVolumeReceipt {
        native_authority: None,
        volume_id: home.request.volume_id.clone(),
        request_sha256: home.request.computed_sha256(),
        storage_reference: "fixture-home".into(),
        storage_generation: "fixture-volume-generation".into(),
    })
    .unwrap();
    sandbox.lifecycle.home = Some(Box::new(home));
    sandbox.validate().expect("valid startup parent fixture");
}
