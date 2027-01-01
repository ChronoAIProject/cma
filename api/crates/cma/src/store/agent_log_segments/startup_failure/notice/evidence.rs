use super::*;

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
    let (Ok(witness), Some(payload)) = (row.get_document(NOTICE), row.get("startup_open_payload"))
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
    if witness.get_str("open_payload_sha256").ok() != Some(digest.as_str()) {
        return Ok(false);
    }
    reconciled.revision = claim.agent.revision;
    reconciled.updated_at.clone_from(&claim.agent.updated_at);
    reconciled.conversation.last_seq = claim.agent.conversation.last_seq;
    Ok(encode(&reconciled)? == claimed)
}

pub(in crate::store::agent_log_segments::startup_failure) async fn starting_agent_for_failed_readback(
    store: &MongoSandboxStore,
    scope: &mut TransactionScope<'_>,
    row: &Document,
    persisted: &Agent,
    claim: &AgentStartupClaim,
    reservation: &Document,
) -> Result<Agent, ApplyError> {
    let mut starting = claim.agent.clone();
    let Ok(witness) = row.get_document(NOTICE) else {
        return Ok(starting);
    };
    if witness.get_str("operation_id").ok() != Some(claim.lease.op_id.as_str())
        || witness.get_i64("prior_revision").ok()
            != Some(signed(starting.revision, "Agent revision").map_err(invalid)?)
    {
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
    if witness.get_str("open_payload_sha256").ok() != Some(open_digest)
        || witness.get_i64("originating_fence").ok()
            != Some(
                signed(claim.lease.originating_fence(), "Agent originating fence")
                    .map_err(invalid)?,
            )
        || witness.get_i64("revision").ok()
            != Some(signed(revision, "Agent notice revision").map_err(invalid)?)
        || witness.get_i64("log_head").ok()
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
