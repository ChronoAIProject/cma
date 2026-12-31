//! What the stored sign-in notice proves about the Agent of a claimed startup.
use cma_kit_mongo::{record_bson, signed};
use layer2_core::{
    profiles::{content_digest, SkillRef},
    sandbox::{
        store::{AgentStartupClaim, SandboxStoreError},
        Agent, AgentLogEntry, AgentLogKind, ResolvedAgentSkill,
    },
};
use layer3_adapter::wire::v4::OpenAgentCompletePayload;
use mongodb::bson::{deserialize_from_bson, doc, Bson, Document};

use super::NOTICE;
use crate::{
    agent_log_codec::{log_id, read_entry},
    agent_log_segment_reads::range_transaction,
    agent_log_segments::{
        log_store::AgentLogs,
        read_observation::ReadPort,
        startup_failure::projection::classification::{invalid, ApplyError},
        transaction_scope::TransactionScope,
    },
    agent_log_storage::legacy_proof::rules::agent_unchanged,
    startup_open::matches_new_skill_pin,
};

#[doc(hidden)]
pub mod rules;
use rules::{
    notice_covers, notice_is_recorded, notice_numbers, notice_position, notice_use,
    pinned_by_startup, startup_record_matches, NoticeClaim, NoticeNumber, NoticeNumbers, NoticeUse,
    NumbersRefusal, StoredNotice,
};

// formal: core — Select the claimed revision, or the next one with the complete notice of this startup. | BSON and MongoDB query | Every number of the second condition comes from the claim. | agent_log_segments::startup_failure::notice::evidence::rules::notice_numbers
pub fn startup_revision_filter(
    claim: &AgentStartupClaim,
) -> Result<Vec<Document>, SandboxStoreError> {
    let numbers = claimed_numbers(claim)?;
    Ok(vec![
        doc! {"revision": numbers.prior},
        doc! {
            "revision": numbers.revision, "last_seq": numbers.position,
            "startup_sign_in_notice.operation_id": &claim.lease.op_id,
            "startup_sign_in_notice.originating_fence": numbers.origin,
            "startup_sign_in_notice.prior_revision": numbers.prior,
            "startup_sign_in_notice.revision": numbers.revision,
            "startup_sign_in_notice.log_head": numbers.position,
        },
    ])
}

// formal: core — Report each refused number of a claim in its original words. | SandboxStoreError | The last revision is a conflict and the last position a sequence conflict. | agent_log_segments::startup_failure::notice::evidence::rules::notice_numbers
fn claimed_numbers(claim: &AgentStartupClaim) -> Result<NoticeNumbers, SandboxStoreError> {
    match notice_numbers(&notice_claim(claim)) {
        Ok(numbers) => Ok(numbers),
        Err(NumbersRefusal::LastRevision) => Err(SandboxStoreError::Conflict),
        Err(NumbersRefusal::LastPosition) => Err(SandboxStoreError::SequenceConflict),
        Err(NumbersRefusal::TooLarge(number)) => Err(SandboxStoreError::Corrupt(too_large(
            number,
            "Agent log sequence",
        ))),
    }
}

// formal: no decision — Copy the operation and the numbers that the startup was claimed at.
fn notice_claim(claim: &AgentStartupClaim) -> NoticeClaim<'_> {
    NoticeClaim {
        operation: claim.lease.op_id.as_str(),
        revision: claim.agent.revision,
        position: claim.agent.conversation.last_seq,
        origin: claim.lease.originating_fence(),
    }
}

// formal: blocked — Name the field of a number that BSON cannot store. | Mongo kit integer conversion | The number itself is refused by notice_numbers or notice_use. | agent_startup_notice::a_number_beyond_bson_is_refused_in_its_own_words
pub(super) fn too_large(number: NoticeNumber, position: &str) -> String {
    let (value, field) = match number {
        NoticeNumber::Prior(value) => (value, "Agent revision"),
        NoticeNumber::Origin(value) => (value, "Agent originating fence"),
        NoticeNumber::Revision(value) => (value, "Agent notice revision"),
        NoticeNumber::Position(value) => (value, position),
    };
    signed(value, field).err().unwrap_or_default()
}

// formal: no decision — Read each field of a notice in its own BSON type. A missing field or another type is absent.
pub(super) fn stored_notice(witness: &Document) -> StoredNotice<'_> {
    StoredNotice {
        operation: witness.get_str("operation_id").ok(),
        payload: witness.get_str("open_payload_sha256").ok(),
        prior: witness.get_i64("prior_revision").ok(),
        origin: witness.get_i64("originating_fence").ok(),
        revision: witness.get_i64("revision").ok(),
        position: witness.get_i64("log_head").ok(),
    }
}

// formal: core — Compare the stored Agent with the claimed one, as it is and as it was before its own notice. | BSON and the caller's skill policy | Refuse a changed first message before any record is encoded. | agent_log_segments::startup_failure::notice::evidence::rules::startup_record_matches
pub fn matches_startup_record<E>(
    row: &Document,
    current: &Agent,
    claim: &AgentStartupClaim,
    validate_selection: impl FnOnce(&[SkillRef], &[ResolvedAgentSkill]) -> Result<(), E>,
) -> Result<bool, SandboxStoreError> {
    if !agent_unchanged(
        &current.conversation.first_message,
        &claim.agent.conversation.first_message,
        |stored, claimed| stored == claimed,
    ) {
        return Ok(false);
    }
    let claimed = encoded(&claim.agent)?;
    let reconciled = before_pin(row, current, claim, validate_selection)?;
    let stored = encoded(&reconciled)?;
    startup_record_matches(&stored, &claimed, <Bson as PartialEq>::eq, || {
        before_notice(row, reconciled, claim)
    })
}

// formal: no decision — Encode the complete Agent record.
pub(super) fn encoded(agent: &Agent) -> Result<Bson, SandboxStoreError> {
    record_bson(agent).map_err(SandboxStoreError::Corrupt)
}

// formal: core — Leave out the skills that this startup pinned itself. | BSON, Open payload codec and the caller's skill policy | Skills that were claimed stay without a look at the pin. | agent_log_segments::startup_failure::notice::evidence::rules::pinned_by_startup
fn before_pin<E>(
    row: &Document,
    current: &Agent,
    claim: &AgentStartupClaim,
    validate_selection: impl FnOnce(&[SkillRef], &[ResolvedAgentSkill]) -> Result<(), E>,
) -> Result<Agent, SandboxStoreError> {
    let mut before = current.clone();
    if pinned_by_startup(claim.agent.work.resolved_skills.as_ref(), || {
        matches_new_skill_pin(row, current, claim, validate_selection)
    })? {
        before.work.resolved_skills = None;
    }
    Ok(before)
}

// formal: core — Return the record as it was before the notice of this startup. | BSON and Open payload codec | A row without a notice or without its Open request has no earlier record. | agent_log_segments::startup_failure::notice::evidence::rules::notice_covers
fn before_notice(
    row: &Document,
    mut stored: Agent,
    claim: &AgentStartupClaim,
) -> Result<Option<Bson>, SandboxStoreError> {
    let numbers = claimed_numbers(claim)?;
    let (Ok(witness), Some(payload)) = (row.get_document(NOTICE), row.get("startup_open_payload"))
    else {
        return Ok(None);
    };
    if !notice_covers(
        (row.get_i64("revision").ok(), row.get_i64("last_seq").ok()),
        &stored_notice(witness),
        claim.lease.op_id.as_str(),
        &numbers,
        || payload_digest(payload),
    )? {
        return Ok(None);
    }
    stored.revision = claim.agent.revision;
    stored.updated_at.clone_from(&claim.agent.updated_at);
    stored.conversation.last_seq = claim.agent.conversation.last_seq;
    encoded(&stored).map(Some)
}

// formal: no decision — Digest the decoded Open request. Either codec refusal is corrupt with its own text.
fn payload_digest(payload: &Bson) -> Result<String, SandboxStoreError> {
    deserialize_from_bson::<OpenAgentCompletePayload>(payload.clone())
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
        .and_then(|open| {
            content_digest(&open).map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
        })
}

// formal: core — Continue the claimed Agent at the numbers of its own recorded notice. | BSON and MongoDB driver | Another notice leaves the claimed Agent as it is, and a notice without its log row is a conflict. | agent_log_segments::startup_failure::notice::evidence::rules::notice_use
pub async fn starting_agent_for_failed_readback(
    store: AgentLogs<'_, impl Sync, impl ReadPort>,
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
    let payload = reservation.get_str("open_payload_sha256");
    let used = notice_use(
        &stored_notice(witness),
        &notice_claim(claim),
        payload.as_ref().ok().copied(),
    );
    let (revision, position) = match used {
        NoticeUse::Unused => return Ok(starting),
        NoticeUse::NoPayload => return payload.map(|_| starting).map_err(invalid),
        NoticeUse::Conflict => return Err(SandboxStoreError::Conflict.into()),
        NoticeUse::LastPosition => return Err(SandboxStoreError::SequenceConflict.into()),
        NoticeUse::TooLarge(number) => {
            return Err(invalid(too_large(number, "Agent notice sequence")))
        }
        NoticeUse::Continue { revision, position } => (revision, position),
    };
    let digest = witness.get_str("notice_sha256").map_err(invalid)?;
    if !notice_log_matches(store, scope, persisted, witness, digest).await? {
        return Err(SandboxStoreError::Conflict.into());
    }
    starting.revision = revision;
    starting.conversation.last_seq = position;
    Ok(starting)
}

// formal: core — Find the sign-in request of a notice at its position in the log. | BSON and MongoDB driver | A notice with another digest or outside its log is refused before the log is read. | agent_log_segments::startup_failure::notice::evidence::rules::notice_is_recorded
pub async fn notice_log_matches(
    store: AgentLogs<'_, impl Sync, impl ReadPort>,
    scope: &mut TransactionScope<'_>,
    agent: &Agent,
    witness: &Document,
    expected_digest: &str,
) -> Result<bool, ApplyError> {
    let Some(position) = notice_position(
        witness.get_str("notice_sha256").ok(),
        expected_digest,
        witness.get_i64("log_head").ok(),
        agent.conversation.last_seq,
    ) else {
        return Ok(false);
    };
    let Some(log) = recorded_entry(store, scope, agent, position).await? else {
        return Ok(false);
    };
    notice_is_recorded(
        (log.agent_id.as_str(), agent.id.as_str()),
        (log.seq, position),
        matches!(log.kind, AgentLogKind::SignInRequired { .. }),
        expected_digest,
        || content_digest(&log.kind).map_err(invalid),
    )
}

// formal: core — Read one position of the unchanged log. | BSON and MongoDB driver | A log without a segmented format has the position in its own row. | agent_log_segment_reads::rules::range_plan
async fn recorded_entry(
    store: AgentLogs<'_, impl Sync, impl ReadPort>,
    scope: &mut TransactionScope<'_>,
    agent: &Agent,
    position: u64,
) -> Result<Option<AgentLogEntry>, ApplyError> {
    let segmented = range_transaction(store, agent, scope.session(), position - 1, position, false)
        .await
        .map_err(ApplyError::log)?;
    match segmented {
        Some(entries) => Ok(entries.into_iter().next()),
        None => Ok(scope
            .find_one(store.agent_log, doc! {"_id": log_id(&agent.id, position)})
            .await?
            .as_ref()
            .map(read_entry)
            .transpose()?),
    }
}
