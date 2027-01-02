//! Aggregate CAS and worktree writes inside the publication transaction.
use super::startup_open::{startup_attachment, startup_open_provenance};
use super::*;
use cma_am_mongo_primitives::guarded::GuardedWriteError;
use cma_core_store::operation_rules::startup_readback_rules::{
    startup_ready_event_read, startup_ready_log_head, startup_ready_publication_read,
    startup_ready_readback_step, startup_ready_receipt_identity_step, startup_ready_worktree_read,
    ReadyAgentIdentity, ReadyEvent, ReadyEventKind, ReadyEventRead, ReadyLogHead, ReadyLogRead,
    ReadyPublicationFields, ReadyPublicationRead, ReadyReadback, ReadyReadbackStep,
    ReadyReceiptFields, ReadyReceiptIdentity, ReadyReceiptIdentityStep, ReadyReceiptRead,
    ReadyWorktreePath, ReadyWorktreeRead,
};
use cma_core_store::operation_rules::startup_ready_record_rules::{
    ready_record_equal, startup_ready_log_pair,
};
use layer2_core::sandbox::store::{
    AgentStartupClaim, AgentStartupPublication as StartupOutcome, AgentStartupReady,
};
use mongodb::ClientSession;

// formal: blocked — Read the Ready witness and its current evidence in one session. | MongoDB and BSON | startup_ready_readback_step selects the next exact parent, publication, command, event or log observation and refuses incomplete evidence. | store::agent_worker_transaction::prepared_open_ready_tests::c3b_shard_claim_and_ready_replay_preserve_lineage
pub(super) async fn read_startup_witness(
    store: &MongoSandboxStore,
    claim: &AgentStartupClaim,
    proof: &AgentStartupReady,
    current: &Agent,
    row: &Document,
    session: &mut ClientSession,
) -> Result<StartupOutcome, GuardedWriteError> {
    use super::prepared_replay::READY_WITNESS;
    use crate::store::{agent_log_segment_reads, agent_log_segments::admission::first_message};
    let mut ready = ReadyReadback {
        receipt: None,
        parents: None,
        publication: None,
        worktree: None,
        first_command: None,
        expected_command: claim.first_command.as_ref(),
        release: None,
        event: None,
        log_authority: None,
        segmented_log: None,
        legacy_first: None,
        legacy_second: None,
    };
    let mut witness = None;
    let mut hierarchy = None;
    let mut numbered = None;
    let missing = || invalid_startup("Agent startup readback lost an earlier observation");
    loop {
        match startup_ready_readback_step(&ready) {
            ReadyReadbackStep::ReadReceipt => {
                witness = row.get_document(READY_WITNESS).ok();
                ready.receipt = Some(match witness {
                    None => ReadyReceiptRead::Absent,
                    Some(record) => read_receipt_identity(claim, proof, current, record)?,
                });
            }
            ReadyReadbackStep::ReadParents => {
                hierarchy =
                    super::prepared_open_ready::startup_hierarchy(store, current, session).await?;
                ready.parents = Some(hierarchy.is_some());
            }
            ReadyReadbackStep::ReadPublication => {
                ready.publication = Some(read_publication_evidence(
                    claim,
                    proof,
                    current,
                    row,
                    witness.ok_or_else(missing)?,
                )?);
            }
            ReadyReadbackStep::ReadWorktree => {
                ready.worktree = Some(read_worktree_evidence(
                    hierarchy.as_ref().ok_or_else(missing)?,
                    claim,
                    proof,
                    witness.ok_or_else(missing)?,
                )?);
            }
            ReadyReadbackStep::ReadFirstCommand => {
                ready.first_command = Some(
                    match first_message::command_witness(store, row, current, session).await {
                        Ok(first) => {
                            ready_record_equal(
                                first.receipt.as_ref(),
                                claim.first_command.as_ref(),
                                PartialEq::eq,
                            ) && ready_record_equal(
                                first.hold.as_ref(),
                                claim.first_command_hold.as_ref(),
                                PartialEq::eq,
                            )
                        }
                        Err(GuardedWriteError::Invalid(_)) => false,
                        Err(error) => return Err(error),
                    },
                );
            }
            ReadyReadbackStep::CheckRelease(command) => {
                let operation =
                    super::startup_open::startup_command_operation(row, current, &claim.lease)
                        .map_err(invalid_startup)?;
                ready.release = Some(
                    first_message::release_matches(
                        store,
                        current,
                        &claim.lease,
                        command,
                        &operation,
                        session,
                    )
                    .await?,
                );
            }
            ReadyReadbackStep::ReadEvent => {
                ready.event = Some(
                    startup_event_matches(store, current, witness.ok_or_else(missing)?, session)
                        .await?,
                );
            }
            ReadyReadbackStep::PrepareLogRead => {
                numbered = ready_witness_logs(claim, proof, current, witness.ok_or_else(missing)?)?;
                ready.log_authority = Some(numbered.is_some());
            }
            ReadyReadbackStep::ReadSegmentedLog => {
                let logs = numbered.as_ref().ok_or_else(missing)?;
                let published = agent_log_segment_reads::range_transaction(
                    store.logs(),
                    current,
                    session,
                    logs[0].seq - 1,
                    logs[1].seq,
                    false,
                )
                .await
                .map_err(startup_log_error)?;
                ready.segmented_log = Some(match published {
                    None => ReadyLogRead::Legacy,
                    Some(entries)
                        if ready_record_equal(
                            Some(entries.as_slice()),
                            Some(logs.as_slice()),
                            PartialEq::eq,
                        ) =>
                    {
                        ReadyLogRead::Exact
                    }
                    Some(_) => ReadyLogRead::Different,
                });
            }
            ReadyReadbackStep::ReadLegacyFirst => {
                let logs = numbered.as_ref().ok_or_else(missing)?;
                ready.legacy_first =
                    Some(legacy_ready_entry_matches(store, current, &logs[0], session).await?);
            }
            ReadyReadbackStep::ReadLegacySecond => {
                let logs = numbered.as_ref().ok_or_else(missing)?;
                ready.legacy_second =
                    Some(legacy_ready_entry_matches(store, current, &logs[1], session).await?);
            }
            ReadyReadbackStep::Replayed => return Ok(StartupOutcome::Replayed),
            ReadyReadbackStep::Superseded => return Ok(StartupOutcome::Superseded),
            ReadyReadbackStep::Unresolved => return Ok(StartupOutcome::Unresolved),
        }
    }
}

fn read_receipt_identity(
    claim: &AgentStartupClaim,
    proof: &AgentStartupReady,
    current: &Agent,
    witness: &Document,
) -> Result<ReadyReceiptRead, GuardedWriteError> {
    let proof_bson = record_bson(proof).map_err(invalid_startup)?;
    let command_bson = record_bson(&claim.first_command).map_err(invalid_startup)?;
    let hold_bson = record_bson(&claim.first_command_hold).map_err(invalid_startup)?;
    let identity = ReadyReceiptIdentity {
        operation: &claim.lease.op_id,
        origin: i64::try_from(claim.lease.originating_fence()).ok(),
        member: &claim.lease.owner_member,
        agent: ready_agent_identity(&claim.agent),
        request_digest: &proof.open_request_sha256,
        conversation: &proof.conversation_id,
        generation: proof.runtime_generation,
    };
    let mut stored = ReadyReceiptFields {
        operation: witness.get_str("operation_id").ok(),
        origin: witness.get_i64("originating_fence").ok(),
        member: witness.get_str("owner_member").ok(),
        created_at: witness.get_str("agent_created_at").ok(),
        agent: ready_agent_identity(current),
        request_digest: witness.get_str("open_request_sha256").ok(),
        status: current.status,
        conversation: current.conversation.conversation_id.as_deref(),
        generation: current.conversation.runtime_generation,
        worktree_source: None,
        receiver_epoch: None,
        proof_matches: ready_record_equal(Some(&proof_bson), witness.get("proof"), PartialEq::eq),
        first_command_matches: ready_record_equal(
            Some(&command_bson),
            witness.get("first_command"),
            PartialEq::eq,
        ),
        first_command_hold_matches: ready_record_equal(
            Some(&hold_bson),
            witness.get("first_command_hold"),
            PartialEq::eq,
        ),
    };
    loop {
        match startup_ready_receipt_identity_step(&identity, &stored) {
            ReadyReceiptIdentityStep::CompareWorktreeSource => {
                let original = record_bson(&claim.worktree).map_err(invalid_startup)?;
                stored.worktree_source = Some(ready_record_equal(
                    Some(&original),
                    witness.get("worktree_source"),
                    PartialEq::eq,
                ));
            }
            ReadyReceiptIdentityStep::CompareReceiverEpoch => {
                let epoch = record_bson(&claim.receiver_epoch).map_err(invalid_startup)?;
                stored.receiver_epoch = Some(ready_record_equal(
                    Some(&epoch),
                    witness.get("receiver_epoch"),
                    PartialEq::eq,
                ));
            }
            ReadyReceiptIdentityStep::ForeignClaim => return Ok(ReadyReceiptRead::ForeignClaim),
            ReadyReceiptIdentityStep::ExactClaim => return Ok(ReadyReceiptRead::ExactClaim),
        }
    }
}

fn ready_agent_identity(agent: &Agent) -> ReadyAgentIdentity<'_> {
    ReadyAgentIdentity {
        created_at: &agent.created_at,
        creation_fingerprint: &agent.creation_fingerprint,
        owner: agent.owner.as_str(),
        sandbox: agent.sandbox_id.as_str(),
        workspace: agent.workspace_id.as_str(),
        worktree: agent.worktree_id.as_str(),
    }
}

fn read_publication_evidence(
    claim: &AgentStartupClaim,
    proof: &AgentStartupReady,
    current: &Agent,
    row: &Document,
    witness: &Document,
) -> Result<bool, GuardedWriteError> {
    let Some(provenance) = startup_open_provenance(claim).map_err(invalid_startup)? else {
        return Ok(false);
    };
    let recorded_skills = witness.get("resolved_skills");
    let mut evidence = ReadyPublicationFields {
        provenance: None,
        attachment: None,
        pending_provenance: row.contains_key("startup_open_provenance"),
        pending_payload: row.contains_key("startup_open_payload"),
        pending_skills: row.contains_key(super::startup_open::RESOLVED_SKILLS),
        has_recorded_skills: recorded_skills.is_some(),
        resolved_skills: None,
    };
    loop {
        match startup_ready_publication_read(&evidence) {
            ReadyPublicationRead::CompareProvenance => {
                let expected = record_bson(&provenance).map_err(invalid_startup)?;
                evidence.provenance = Some(ready_record_equal(
                    Some(&expected),
                    witness.get("open_provenance"),
                    PartialEq::eq,
                ));
            }
            ReadyPublicationRead::CompareAttachment => {
                let expected = startup_attachment(claim, proof, &provenance)?;
                evidence.attachment = Some(ready_record_equal(
                    Some(&expected),
                    row.get_document("runtime_attachment").ok(),
                    PartialEq::eq,
                ));
            }
            ReadyPublicationRead::CompareSkills => {
                let current_skills =
                    record_bson(&current.work.resolved_skills).map_err(invalid_startup)?;
                evidence.resolved_skills = Some(ready_record_equal(
                    recorded_skills,
                    Some(&current_skills),
                    PartialEq::eq,
                ));
            }
            ReadyPublicationRead::Unresolved => return Ok(false),
            ReadyPublicationRead::Exact => return Ok(true),
        }
    }
}

fn read_worktree_evidence(
    hierarchy: &super::prepared_open_ready::StartupHierarchy,
    claim: &AgentStartupClaim,
    proof: &AgentStartupReady,
    witness: &Document,
) -> Result<bool, GuardedWriteError> {
    let worktree = &hierarchy.worktree;
    let parents = super::prepared_open_ready::same_startup_parents(hierarchy, claim);
    let actual = ReadyWorktreePath {
        path: &worktree.path,
        branch: &worktree.branch,
        base_commit: &worktree.base_commit,
    };
    let expected = ReadyWorktreePath {
        path: &proof.worktree_path,
        branch: &proof.worktree_branch,
        base_commit: &proof.worktree_base_commit,
    };
    let mut comparison = None;
    loop {
        match startup_ready_worktree_read(parents, worktree.status, actual, expected, comparison) {
            ReadyWorktreeRead::EncodeWorktree => {
                let postimage = record_bson(worktree).map_err(invalid_startup)?;
                comparison = Some(ready_record_equal(
                    Some(&postimage),
                    witness.get("worktree"),
                    PartialEq::eq,
                ));
            }
            ReadyWorktreeRead::Exact => return Ok(true),
            ReadyWorktreeRead::Unresolved => return Ok(false),
        }
    }
}

// formal: blocked — Admit the exact pair of recorded Ready entries only while the aggregate covers that log head. | BSON and encoded Agent log entries | Decode the witness, resolve the legacy or explicit source head and compare the expected entries before passing the stored log range onward. | store::agent_worker_transaction::prepared_open_ready_tests::c3b_shard_claim_and_ready_replay_preserve_lineage
fn ready_witness_logs(
    claim: &AgentStartupClaim,
    proof: &AgentStartupReady,
    current: &Agent,
    witness: &Document,
) -> Result<Option<[AgentLogEntry; 2]>, GuardedWriteError> {
    let Some(logs) = witness.get("logs").and_then(|value| {
        mongodb::bson::deserialize_from_bson::<[AgentLogEntry; 2]>(value.clone()).ok()
    }) else {
        return Ok(None);
    };
    let recorded_head = |field| match witness.get(field) {
        None => ReadyLogHead::Missing,
        Some(Bson::Int64(value)) => ReadyLogHead::Recorded(*value),
        Some(_) => ReadyLogHead::Invalid,
    };
    let Some(source_head) = startup_ready_log_head(
        claim.agent.conversation.last_seq,
        recorded_head("claim_log_head"),
        recorded_head("source_log_head"),
    ) else {
        return Ok(None);
    };
    let expected = super::prepared_replay::ready_logs(
        &claim.agent.id,
        source_head,
        proof,
        &logs[0].appended_at,
    )?;
    Ok(startup_ready_log_pair(
        (&expected, &logs),
        PartialEq::eq,
        logs[1].seq,
        current.conversation.last_seq,
    )
    .then_some(logs))
}

async fn legacy_ready_entry_matches(
    store: &MongoSandboxStore,
    current: &Agent,
    entry: &AgentLogEntry,
    session: &mut ClientSession,
) -> Result<bool, GuardedWriteError> {
    let actual = store
        .agent_log
        .find_one(doc! {"_id": cma_core_store::agent_log_codec::log_id(&current.id, entry.seq)})
        .session(session)
        .await?
        .map(|row| cma_core_store::agent_log_codec::read_entry(&row))
        .transpose()
        .map_err(invalid_startup)?;
    Ok(ready_record_equal(
        Some(entry),
        actual.as_ref(),
        PartialEq::eq,
    ))
}

pub(super) async fn append_startup_event(
    store: &MongoSandboxStore,
    agent: &Agent,
    at: &str,
    session: &mut ClientSession,
) -> Result<SandboxEvent, GuardedWriteError> {
    append_in_transaction(
        store,
        session,
        &agent.sandbox_id,
        at.to_owned(),
        startup_event(agent),
    )
    .await
    .map_err(|error| match error {
        TransactionEventError::Driver(error) => error.into(),
        TransactionEventError::Domain(error) => invalid_startup(error),
    })
}

async fn startup_event_matches(
    store: &MongoSandboxStore,
    agent: &Agent,
    receipt: &Document,
    session: &mut ClientSession,
) -> Result<bool, GuardedWriteError> {
    use crate::store::sandbox_events::{event_id, read_event};
    let event = receipt
        .get("sandbox_event")
        .and_then(|value| mongodb::bson::deserialize_from_bson::<SandboxEvent>(value.clone()).ok());
    let observed = event.as_ref().map(|event| ReadyEvent {
        sandbox: event.sandbox_id.as_str(),
        sequence: event.seq,
        change: match &event.kind {
            layer2_core::sandbox::SandboxEventKind::AgentStatusChanged { agent_id, from, to } => {
                Some(ReadyEventKind {
                    agent: agent_id.as_str(),
                    from: *from,
                    to: *to,
                })
            }
            _ => None,
        },
    });
    let mut compared = None;
    loop {
        match startup_ready_event_read(
            agent.sandbox_id.as_str(),
            agent.id.as_str(),
            observed,
            compared,
        ) {
            ReadyEventRead::ReadStored(sequence) => {
                let actual = store
                    .sandbox_events
                    .find_one(doc! {"_id": event_id(&agent.sandbox_id, sequence)})
                    .session(&mut *session)
                    .await?
                    .map(|row| read_event(&row))
                    .transpose()
                    .map_err(invalid_startup)?;
                compared = Some(ready_record_equal(
                    event.as_ref(),
                    actual.as_ref(),
                    PartialEq::eq,
                ));
            }
            ReadyEventRead::Exact => return Ok(true),
            ReadyEventRead::Unresolved => return Ok(false),
        }
    }
}

fn startup_event(agent: &Agent) -> layer2_core::sandbox::SandboxEventKind {
    layer2_core::sandbox::SandboxEventKind::AgentStatusChanged {
        agent_id: agent.id.clone(),
        from: AgentStatus::Starting,
        to: AgentStatus::Ready,
    }
}

pub(super) fn startup_log_error(error: TransactionLogError) -> GuardedWriteError {
    match error {
        TransactionLogError::Driver(error) => error.into(),
        TransactionLogError::Domain(error) => invalid_startup(error),
    }
}

fn invalid_startup(error: impl std::fmt::Display) -> GuardedWriteError {
    GuardedWriteError::Invalid(error.to_string())
}

pub(super) fn is_effect_free_workspace_wait_requeue(
    current: &Agent,
    mutation: &AgentWorkMutation,
) -> bool {
    // An ordinary wait is immediately due. A requeue after a confirmed abort may be delayed.
    current.status == AgentStatus::Starting
        && mutation.agent.status == AgentStatus::Starting
        && numbered_publication(current, mutation, MajorOpKind::StartAgent)
        && current.has_no_runtime_effects()
        && mutation.agent.work.ready_at >= mutation.appended_at
        && mutation.agent_logs.is_empty()
        && mutation.worktree.is_none()
        && mutation.sandbox_event.is_none()
}

pub(super) fn fence_publication_only_work_lease(
    filter: &mut Document,
    current: &Agent,
    mutation: &AgentWorkMutation,
) {
    if (numbered_publication(current, mutation, MajorOpKind::StartAgent)
        && current.has_no_runtime_effects())
        || (publishes_stop(current, mutation)
            && !current.has_no_runtime_effects()
            && current.work.receipts == mutation.agent.work.receipts)
    {
        filter.insert(
            "$expr",
            doc! {
                "$gt": [
                    { "$dateFromString": {
                        "dateString": "$work_lease_expires_at", "onError": null, "onNull": null,
                    }},
                    "$$NOW",
                ],
            },
        );
    }
}

pub(super) async fn advance_agent(
    store: &MongoSandboxStore,
    current_row: &Document,
    current: &Agent,
    next: &Agent,
    mutation: &AgentWorkMutation,
    integrity: mongodb::bson::Document,
    session: &mut mongodb::ClientSession,
) -> Result<(), ApplyError> {
    let lease = current
        .work
        .lease
        .as_ref()
        .ok_or(ApplyError::Domain(SandboxStoreError::Conflict))?;
    let mut fields = agent_replacement_fields(next).map_err(ApplyError::Domain)?;
    crate::store::agent_conversation_store::carry_checkpoint_fields(
        current_row,
        current,
        next,
        &mut fields,
    )
    .map_err(ApplyError::Domain)?;
    fields.insert("agent_log_integrity_v1", integrity);
    fields.insert(
        "last_seq",
        signed(next.conversation.last_seq, "agent log sequence")
            .map_err(SandboxStoreError::Corrupt)
            .map_err(ApplyError::Domain)?,
    );
    let mut filter = doc! {
        "_id": current.id.as_str(),
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "revision": signed(mutation.expected_agent_revision, "agent revision")
            .map_err(|_| ApplyError::Domain(SandboxStoreError::Conflict))?,
        "last_seq": signed(current.conversation.last_seq, "agent log sequence")
            .map_err(SandboxStoreError::Corrupt)
            .map_err(ApplyError::Domain)?,
        "channel_reuse_cleanup_execution": { "$exists": false },
        "channel_history_seal": { "$exists": false },
        "work_lease_holder": &mutation.holder,
        "work_lease_fence": signed(mutation.fence, "agent work lease fence")
            .map_err(|_| ApplyError::Domain(SandboxStoreError::Conflict))?,
        "work_lease_expires_at": &lease.expires_at,
        "work_next_fence": signed(current.work.next_fence, "agent work next fence")
            .map_err(|_| ApplyError::Domain(SandboxStoreError::Conflict))?,
    };
    owner_stop::fence_live_lease(&mut filter, mutation);
    restart_ready::fence_live_lease(&mut filter, current);
    fence_publication_only_work_lease(&mut filter, current, mutation);
    let advanced = store
        .agents
        .update_one(filter, doc! { "$set": fields })
        .session(session)
        .await
        .map_err(classify_aggregate_write)?;
    if advanced.matched_count == 1 {
        Ok(())
    } else {
        Err(ApplyError::Domain(SandboxStoreError::Conflict))
    }
}

pub(super) async fn advance_worktree(
    store: &MongoSandboxStore,
    current: &Worktree,
    next: &Worktree,
    session: &mut mongodb::ClientSession,
) -> Result<(), ApplyError> {
    let agent_id = current
        .agent_id
        .as_ref()
        .map(|id| Bson::String(id.as_str().to_owned()))
        .unwrap_or(Bson::Null);
    let advanced = store
        .worktrees
        .update_one(
            doc! {
                "_id": current.id.as_str(),
                "document_schema_version": DOCUMENT_SCHEMA_VERSION,
                "workspace_id": current.workspace_id.as_str(),
                "sandbox_id": current.sandbox_id.as_str(),
                "owner": current.owner.as_str(),
                "name": &current.name,
                "status": record_bson(&current.status)
                    .map_err(SandboxStoreError::Corrupt)
                    .map_err(ApplyError::Domain)?,
                "revision": signed(current.revision, "worktree revision")
                    .map_err(|_| ApplyError::Domain(SandboxStoreError::Conflict))?,
                "record.path": &current.path,
                "record.branch": &current.branch,
                "record.base_commit": &current.base_commit,
                "record.agent_id": agent_id,
            },
            doc! { "$set": worktree_replacement_fields(next).map_err(ApplyError::Domain)? },
        )
        .session(session)
        .await
        .map_err(classify_aggregate_write)?;
    if advanced.matched_count == 1 {
        Ok(())
    } else {
        Err(ApplyError::Domain(SandboxStoreError::Conflict))
    }
}

fn classify_aggregate_write(error: mongodb::error::Error) -> ApplyError {
    if is_duplicate_key(&error) {
        ApplyError::Domain(SandboxStoreError::Duplicate)
    } else {
        ApplyError::Driver(error)
    }
}

#[inline(never)]
pub(super) fn fence_retired_sandbox<'a>(
    store: &'a MongoSandboxStore,
    current: &'a Agent,
    current_worktree: &'a Worktree,
    entry_count: u64,
    mutation: &'a AgentWorkMutation,
    session: &'a mut mongodb::ClientSession,
) -> impl std::future::Future<Output = Result<(), ApplyError>> + Send + 'a {
    Box::pin(async move {
        let sandbox = store
            .sandboxes
            .find_one(doc! { "_id": current.sandbox_id.as_str() })
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?
            .as_ref()
            .map(crate::store::sandboxes::read_sandbox)
            .transpose()
            .map_err(ApplyError::Domain)?
            .ok_or(ApplyError::Domain(SandboxStoreError::NotFound))?;
        let no_runtime_proof =
            layer2_core::sandbox::store::retiring_sandbox_process_is_absent(current, &sandbox);
        if publishes_stop(current, mutation)
            && !no_runtime_proof
            && layer2_core::sandbox::store::missing_runtime_stop_is_eligible(current, &sandbox)
            && !store.missing_runtime_stop_enabled
        {
            return Err(ApplyError::Domain(SandboxStoreError::Conflict));
        }
        validate_agent_work_mutation_with_sandbox(
            current,
            current_worktree,
            entry_count,
            mutation,
            &sandbox,
        )
        .map_err(|error| contention::validation_error(current, mutation, error))?;
        // Serialize the no-runtime proof with any concurrent parent publication.
        let written = store
            .sandboxes
            .update_one(
                crate::store::work_schema::query(doc! {
                    "_id": sandbox.id.as_str(),
                    "document_schema_version": DOCUMENT_SCHEMA_VERSION,
                    "revision": signed(sandbox.revision, "retiring sandbox revision")
                        .map_err(|_| ApplyError::Domain(SandboxStoreError::Conflict))?,
                }),
                doc! { "$inc": { "runtime_writer_claim_fence": 1_i64 } },
            )
            .session(&mut *session)
            .await
            .map_err(|error| {
                contention::phase(mutation, "retired_sandbox_fence", ApplyError::Driver(error))
            })?;
        if written.matched_count != 1 {
            return Err(ApplyError::Domain(SandboxStoreError::Conflict));
        }
        Ok(())
    })
}

pub(super) fn numbered_publication(
    current: &Agent,
    mutation: &AgentWorkMutation,
    kind: MajorOpKind,
) -> bool {
    use layer2_core::sandbox::lifecycle::OpExecPhase;
    current.operation_lease().is_some_and(|lease| {
        lease.op_kind == kind
            && lease.phase == OpExecPhase::Executing
            && lease.op_fence == current.operation_fence()
            && lease.op_fence == mutation.fence
            && lease.owner_member == mutation.holder
    })
}

pub(super) fn publishes_stop(current: &Agent, mutation: &AgentWorkMutation) -> bool {
    current.status == AgentStatus::Stopping
        && mutation.agent.status == AgentStatus::Stopped
        && numbered_publication(current, mutation, MajorOpKind::StopAgent)
}

pub(super) fn binds_workspace(
    current: &Agent,
    tree: &Worktree,
    mutation: &AgentWorkMutation,
) -> bool {
    current.status == AgentStatus::Starting
        && numbered_publication(current, mutation, MajorOpKind::StartAgent)
        && tree.base_commit.is_empty()
        && mutation.worktree.as_ref().is_some_and(|next| {
            next.expected_revision == tree.revision && !next.worktree.base_commit.is_empty()
        })
}
