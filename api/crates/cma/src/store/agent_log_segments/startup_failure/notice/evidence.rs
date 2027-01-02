use super::*;
use cma_core_store::operation_rules::startup_notice_rules::{
    startup_notice_claim_coordinate, startup_notice_open_digest, NoticeClaimCoordinate,
};
use cma_core_store::stored_value::{self, StoredNull, StoredValue};

pub(crate) fn startup_revision_filter(
    claim: &AgentStartupClaim,
) -> Result<Vec<Document>, SandboxStoreError> {
    let number = |value, field| signed(value, field).map_err(SandboxStoreError::Corrupt);
    let prior = number(claim.agent.revision, "Agent revision")?;
    let revision = prior.checked_add(1).ok_or(SandboxStoreError::Conflict)?;
    let seq = number(claim.agent.conversation.last_seq, "Agent log sequence")?
        .checked_add(1)
        .ok_or(SandboxStoreError::SequenceConflict)?;
    let origin = number(claim.lease.originating_fence(), "Agent originating fence")?;
    Ok(vec![
        doc! {"revision": prior},
        doc! {
            "revision": revision, "last_seq": seq,
            "startup_sign_in_notice.operation_id": &claim.lease.op_id,
            "startup_sign_in_notice.originating_fence": origin,
            "startup_sign_in_notice.prior_revision": prior,
            "startup_sign_in_notice.revision": revision,
            "startup_sign_in_notice.log_head": seq,
        },
    ])
}

// formal: blocked — Match the original startup or its exact notice and refuse malformed stored evidence. | BSON and Agent encoding | startup_notice_open_digest decides the exact digest after stored_value::readable distinguishes malformed evidence. | store::agent_log_segments::startup_failure::notice::evidence::tests::startup_record_rejects_malformed_notice_and_preserves_absence
pub(in crate::store) fn matches_startup_record(
    row: &Document,
    current: &Agent,
    claim: &AgentStartupClaim,
) -> Result<bool, SandboxStoreError> {
    if current.conversation.first_message != claim.agent.conversation.first_message {
        return Ok(false);
    }
    let encode = |agent: &Agent| record_bson(agent).map_err(SandboxStoreError::Corrupt);
    let claimed = encode(&claim.agent)?;
    let mut reconciled = current.clone();
    if claim.agent.work.resolved_skills.is_none()
        && crate::store::startup_open::matches_new_skill_pin(row, current, claim)?
    {
        reconciled.work.resolved_skills = None;
    }
    if encode(&reconciled)? == claimed {
        return Ok(true);
    }
    let predicates = startup_revision_filter(claim)?;
    let allowed = &predicates[1];
    let (Some(witness), Some(payload)) = (notice_document(row)?, row.get("startup_open_payload"))
    else {
        return Ok(false);
    };
    if allowed.iter().any(|(field, expected)| {
        let recorded = field
            .strip_prefix("startup_sign_in_notice.")
            .map_or_else(|| row.get(field), |field| witness.get(field));
        recorded != Some(expected)
    }) {
        return Ok(false);
    }
    let open: layer3_adapter::wire::v4::OpenAgentCompletePayload =
        mongodb::bson::deserialize_from_bson(payload.clone())
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    let digest = layer2_core::profiles::content_digest(&open)
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    if !startup_notice_open_digest(notice_text(witness, "open_payload_sha256")?, &digest) {
        return Ok(false);
    }
    reconciled.revision = claim.agent.revision;
    reconciled.updated_at.clone_from(&claim.agent.updated_at);
    reconciled.conversation.last_seq = claim.agent.conversation.last_seq;
    Ok(encode(&reconciled)? == claimed)
}

// formal: blocked — Recover the claimed Agent through the exact notice and preserve typed refusal order. | BSON and MongoDB log read | startup_notice_claim_coordinate decides whether to keep the original claim after stored_value::readable distinguishes malformed evidence. | store::agent_log_segments::startup_failure::notice::evidence::tests::failed_readback_refuses_malformed_witness_before_reading_the_log
pub(in crate::store::agent_log_segments::startup_failure) async fn starting_agent_for_failed_readback(
    store: &MongoSandboxStore,
    scope: &mut TransactionScope<'_>,
    row: &Document,
    persisted: &Agent,
    claim: &AgentStartupClaim,
    reservation: &Document,
) -> Result<Agent, ApplyError> {
    let mut starting = claim.agent.clone();
    let Some(witness) = notice_document(row)? else {
        return Ok(starting);
    };
    if !startup_notice_claim_coordinate(NoticeClaimCoordinate::Operation {
        stored: notice_text(witness, "operation_id")?,
        expected: claim.lease.op_id.as_str(),
    }) || !startup_notice_claim_coordinate(NoticeClaimCoordinate::Revision {
        stored: notice_int64(witness, "prior_revision")?,
        expected: signed(starting.revision, "Agent revision").map_err(invalid)?,
    }) {
        return Ok(starting);
    }
    let revision = starting
        .revision
        .checked_add(1)
        .ok_or(SandboxStoreError::Conflict)?;
    let seq = starting
        .conversation
        .last_seq
        .checked_add(1)
        .ok_or(SandboxStoreError::SequenceConflict)?;
    let open_digest = reservation
        .get_str("open_payload_sha256")
        .map_err(invalid)?;
    if !startup_notice_open_digest(notice_text(witness, "open_payload_sha256")?, open_digest)
        || notice_int64(witness, "originating_fence")?
            != Some(
                signed(claim.lease.originating_fence(), "Agent originating fence")
                    .map_err(invalid)?,
            )
        || notice_int64(witness, "revision")?
            != Some(signed(revision, "Agent notice revision").map_err(invalid)?)
        || notice_int64(witness, "log_head")?
            != Some(signed(seq, "Agent notice sequence").map_err(invalid)?)
    {
        return Err(SandboxStoreError::Conflict.into());
    }
    let digest = witness.get_str("notice_sha256").map_err(invalid)?;
    if !notice_log_matches(store, scope, persisted, witness, digest).await? {
        return Err(SandboxStoreError::Conflict.into());
    }
    starting.revision = revision;
    starting.conversation.last_seq = seq;
    Ok(starting)
}

pub(super) async fn notice_log_matches(
    store: &MongoSandboxStore,
    scope: &mut TransactionScope<'_>,
    agent: &Agent,
    witness: &Document,
    expected_digest: &str,
) -> Result<bool, ApplyError> {
    use crate::store::agent_log_segment_reads;
    use cma_core_store::agent_log_codec;

    if witness.get_str("notice_sha256").ok() != Some(expected_digest) {
        return Ok(false);
    }
    let seq = witness
        .get_i64("log_head")
        .ok()
        .and_then(|value| u64::try_from(value).ok())
        .filter(|seq| *seq > 0 && *seq <= agent.conversation.last_seq);
    let Some(seq) = seq else {
        return Ok(false);
    };
    let log = match agent_log_segment_reads::range_transaction(
        store.logs(),
        agent,
        scope.session(),
        seq - 1,
        seq,
        false,
    )
    .await
    .map_err(ApplyError::log)?
    {
        Some(entries) => entries.into_iter().next(),
        None => scope
            .find_one(
                &store.agent_log,
                doc! {"_id": agent_log_codec::log_id(&agent.id, seq)},
            )
            .await?
            .as_ref()
            .map(agent_log_codec::read_entry)
            .transpose()?,
    };
    let Some(log) = log else {
        return Ok(false);
    };
    Ok(log.agent_id == agent.id
        && log.seq == seq
        && matches!(log.kind, AgentLogKind::SignInRequired { .. })
        && layer2_core::profiles::content_digest(&log.kind).map_err(invalid)? == expected_digest)
}

// formal: no decision — Read the stored notice document. | cma_core_store::stored_value::rules::readable
fn notice_document(row: &Document) -> Result<Option<&Document>, SandboxStoreError> {
    stored_value::readable(
        stored_value::document(row.get(NOTICE), StoredNull::IsMalformed),
        SandboxStoreError::Corrupt("invalid startup_sign_in_notice".into()),
    )
}

// formal: no decision — Read the named text from the stored witness. | cma_core_store::stored_value::rules::readable
fn notice_text<'a>(
    witness: &'a Document,
    field: &str,
) -> Result<Option<&'a str>, SandboxStoreError> {
    notice_value(
        stored_value::text(witness.get(field), StoredNull::IsMalformed),
        field,
    )
}

// formal: no decision — Read the named Int64 from the stored witness. | cma_core_store::stored_value::rules::readable
fn notice_int64(witness: &Document, field: &str) -> Result<Option<i64>, SandboxStoreError> {
    notice_value(
        stored_value::int64(witness.get(field), StoredNull::IsMalformed),
        field,
    )
}

// formal: no decision — Pass the original typed field to the shared reader. | cma_core_store::stored_value::rules::readable
fn notice_value<T>(value: StoredValue<T>, field: &str) -> Result<Option<T>, SandboxStoreError> {
    stored_value::readable(value, field).map_err(|field| {
        SandboxStoreError::Corrupt(format!("invalid startup_sign_in_notice.{field}"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::agent_log_segments::startup_failure::tests::synthetic_purge_claim_and_context;

    #[test]
    fn startup_record_rejects_malformed_notice_and_preserves_absence() {
        use layer3_adapter::wire::v4::{
            AgentProcessPlan, AgentResourcePlan, OpenAgentCompletePayload, WorktreeTarget,
        };
        use layer3_adapter::AgentSlot;

        let (claim, _) = synthetic_purge_claim_and_context("fixture-member");
        let mut current = claim.agent.clone();
        current.revision += 1;
        current.conversation.last_seq += 1;

        let open = OpenAgentCompletePayload {
            rt_op_id: "fixture-open".into(),
            resources: AgentResourcePlan {
                agent_id: AgentSlot::new(claim.agent.id.as_str()),
                worktree: WorktreeTarget {
                    workspace: claim.workspace.id.to_string(),
                    name: "fixture".into(),
                },
                base: "a".repeat(40),
                files: vec![],
                symlinks: vec![],
                skills: vec![],
            },
            launch: AgentProcessPlan {
                program: "fixture".into(),
                args: vec![],
                env: Default::default(),
            },
        };
        let digest = layer2_core::profiles::content_digest(&open).unwrap();
        let witness = doc! {
            "operation_id": &claim.lease.op_id,
            "originating_fence": signed(claim.lease.originating_fence(), "fence").unwrap(),
            "prior_revision": signed(claim.agent.revision, "revision").unwrap(),
            "revision": signed(current.revision, "revision").unwrap(),
            "log_head": signed(current.conversation.last_seq, "head").unwrap(),
        };
        let mut row = doc! {
            "revision": signed(current.revision, "revision").unwrap(),
            "last_seq": signed(current.conversation.last_seq, "head").unwrap(),
            "startup_open_payload": serialize_to_bson(&open).unwrap(),
            (NOTICE): witness,
        };
        assert_eq!(matches_startup_record(&row, &current, &claim), Ok(false));

        row.get_document_mut(NOTICE)
            .unwrap()
            .insert("open_payload_sha256", 7_i64);
        assert_eq!(
            matches_startup_record(&row, &current, &claim),
            Err(SandboxStoreError::Corrupt(
                "invalid startup_sign_in_notice.open_payload_sha256".into()
            )),
        );
        row.get_document_mut(NOTICE)
            .unwrap()
            .insert("open_payload_sha256", digest);
        assert_eq!(matches_startup_record(&row, &current, &claim), Ok(true));
        row.insert(NOTICE, Bson::Null);
        assert_eq!(
            matches_startup_record(&row, &current, &claim),
            Err(SandboxStoreError::Corrupt(
                "invalid startup_sign_in_notice".into()
            )),
        );
        row.remove(NOTICE);
        assert_eq!(matches_startup_record(&row, &current, &claim), Ok(false));
    }

    #[tokio::test]
    async fn failed_readback_refuses_malformed_witness_before_reading_the_log() {
        let client = mongodb::Client::with_uri_str("mongodb://127.0.0.1:1")
            .await
            .unwrap();
        let store = MongoSandboxStore::audit_handles(&client, "fixture_notice_readback");
        let mut session = client.start_session().await.unwrap();
        let mut scope = TransactionScope::start_retirement(&mut session)
            .await
            .unwrap();
        let (claim, _) = synthetic_purge_claim_and_context("fixture-member");
        let reservation = doc! { "open_payload_sha256": "fixture-digest" };
        let witness = doc! {
            "operation_id": &claim.lease.op_id,
            "prior_revision": signed(claim.agent.revision, "revision").unwrap(),
            "open_payload_sha256": "fixture-digest",
            "originating_fence": signed(claim.lease.originating_fence(), "fence").unwrap(),
            "revision": signed(claim.agent.revision + 1, "revision").unwrap(),
            "log_head": signed(claim.agent.conversation.last_seq + 1, "head").unwrap(),
        };
        let absent = starting_agent_for_failed_readback(
            &store,
            &mut scope,
            &Document::new(),
            &claim.agent,
            &claim,
            &reservation,
        )
        .await
        .unwrap();
        assert_eq!(absent, claim.agent);

        let mut without_revision = witness.clone();
        without_revision.remove("prior_revision");
        let unchanged = starting_agent_for_failed_readback(
            &store,
            &mut scope,
            &doc! { (NOTICE): without_revision },
            &claim.agent,
            &claim,
            &reservation,
        )
        .await
        .unwrap();
        assert_eq!(unchanged, claim.agent);

        let malformed_parent = starting_agent_for_failed_readback(
            &store,
            &mut scope,
            &doc! { (NOTICE): "malformed" },
            &claim.agent,
            &claim,
            &reservation,
        )
        .await
        .unwrap_err()
        .into_store();
        assert_eq!(
            malformed_parent,
            SandboxStoreError::Corrupt("invalid startup_sign_in_notice".into())
        );

        for (field, malformed) in [
            ("operation_id", Bson::Int64(1)),
            ("prior_revision", Bson::Int32(1)),
            ("open_payload_sha256", Bson::Null),
            ("originating_fence", Bson::Int32(1)),
            ("revision", Bson::Int32(1)),
            ("log_head", Bson::Int32(1)),
        ] {
            let mut changed = witness.clone();
            changed.insert(field, malformed);
            let actual = starting_agent_for_failed_readback(
                &store,
                &mut scope,
                &doc! { (NOTICE): changed },
                &claim.agent,
                &claim,
                &reservation,
            )
            .await
            .unwrap_err()
            .into_store();
            assert_eq!(
                actual,
                SandboxStoreError::Corrupt(format!("invalid startup_sign_in_notice.{field}"))
            );
        }

        let mut missing_digest = witness;
        missing_digest.remove("open_payload_sha256");
        let missing_digest = starting_agent_for_failed_readback(
            &store,
            &mut scope,
            &doc! { (NOTICE): missing_digest },
            &claim.agent,
            &claim,
            &reservation,
        )
        .await
        .unwrap_err()
        .into_store();
        assert_eq!(missing_digest, SandboxStoreError::Conflict);
    }
}
