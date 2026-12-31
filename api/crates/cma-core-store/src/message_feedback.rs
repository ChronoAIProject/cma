//! Small independent majority-durable owner/message metadata records.

use cma_kit_mongo::transactions::is_duplicate_key;
use futures_util::TryStreamExt;
use layer2_core::sandbox::message_feedback::{
    FeedbackDetails, FeedbackReasonError, FeedbackReasonRequest, MessageFeedback, MessageVote,
};
use layer2_core::sandbox::task_experience::{TaskExperiencePolicy, TaskExperienceWriter};
use layer2_core::{sandbox::AgentReadError, AgentId, SubjectId};
use mongodb::bson::Document;
use mongodb::{bson::doc, options::IndexOptions, IndexModel};
use serde::{Deserialize, Serialize};

use crate::{CoreStore, DOCUMENT_SCHEMA_VERSION};

pub mod rules;
mod store;

pub use store::MongoMessageFeedbackStore;

use rules::{
    feedback_detail_fields, feedback_detail_presence, feedback_expanded, feedback_identity_parts,
    feedback_legacy_encoding, feedback_list_item, feedback_list_query, feedback_list_sequence,
    feedback_read_scope, feedback_reason_admission, feedback_reason_attempt,
    feedback_reason_readback, feedback_reason_write, feedback_vote_attempt,
    feedback_vote_replacement, feedback_vote_retry, feedback_write_matched, feedback_write_plan,
    FeedbackPredecessor, FeedbackRead, FeedbackReasonAdmission, FeedbackReasonAttempt,
    FeedbackReasonReadback, FeedbackReasonWrite, FeedbackSubject, FeedbackVoteAttempt,
    FeedbackWritePlan, StoredFeedbackSubject, StoredVote, VersionFence,
};

pub const COLLECTION: &str = "agent_message_feedback";

// formal: no decision — Construct the fixed unique owner, Agent and message index.
pub fn index() -> IndexModel {
    IndexModel::builder()
        .keys(doc! {"owner": 1, "agent_id": 1, "sequence": 1})
        .options(IndexOptions::builder().unique(true).build())
        .build()
}

#[derive(Debug, Serialize, Deserialize)]
struct Record {
    #[serde(rename = "_id")]
    id: String,
    document_schema_version: i64,
    owner: String,
    agent_id: String,
    sequence: i64,
    #[serde(flatten)]
    details: FeedbackDetails,
    #[serde(skip)]
    expanded: bool,
}

impl Record {
    // formal: no decision — Borrow the decoded key, owner and Agent and copy the signed sequence and schema.
    fn subject(&self) -> StoredFeedbackSubject<'_> {
        StoredFeedbackSubject {
            key: &self.id,
            owner: &self.owner,
            agent: &self.agent_id,
            sequence: self.sequence,
            schema: self.document_schema_version,
        }
    }
}

impl CoreStore {
    // formal: core — Read and decode the BSON row, then apply the proved exact subject and absence decision. | message_feedback::rules::feedback_read_scope
    async fn load_feedback_record(
        &self,
        owner: &SubjectId,
        agent: &AgentId,
        sequence: u64,
    ) -> Result<Option<Record>, AgentReadError> {
        let id = identity(owner, agent, sequence)?;
        let row = self
            .message_feedback_rows()
            .find_one(doc! {"_id": &id})
            .await
            .map_err(unavailable)?
            .map(decode)
            .transpose()?;
        let requested = FeedbackSubject {
            key: &id,
            owner: owner.as_str(),
            agent: agent.as_str(),
            sequence,
        };
        let observed = row.as_ref().map(Record::subject);
        match feedback_read_scope(requested, observed, DOCUMENT_SCHEMA_VERSION) {
            FeedbackRead::Missing => Ok(None),
            FeedbackRead::Accept => Ok(row),
            FeedbackRead::Corrupt => Err(corrupt()),
        }
    }

    // formal: core — Apply the proved expanded-shape, replacement plan and matched-row decisions. MongoDB supplies the write result and duplicate-key error. | message_feedback::rules::feedback_expanded
    async fn replace_feedback_record(
        &self,
        owner: &SubjectId,
        agent: &AgentId,
        sequence: u64,
        previous: Option<&Record>,
        details: FeedbackDetails,
        writer_policy: &TaskExperiencePolicy,
    ) -> Result<bool, AgentReadError> {
        let row = Record {
            id: identity(owner, agent, sequence)?,
            document_schema_version: DOCUMENT_SCHEMA_VERSION,
            owner: owner.to_string(),
            agent_id: agent.to_string(),
            sequence: i64::try_from(sequence).map_err(|_| corrupt())?,
            details,
            expanded: feedback_expanded(
                writer_policy.allows_writer(owner, TaskExperienceWriter::FeedbackDetails),
                previous.map(|row| row.expanded),
            ),
        };
        let document = encode(&row)?;
        let records = self.message_feedback_rows();
        let filter = replacement_filter(
            &row.id,
            previous.map(|record| FeedbackPredecessor {
                version: record.details.version,
                vote: record.details.vote,
            }),
        )?;
        match filter {
            Some(filter) => records
                .replace_one(filter, &document)
                .await
                .map(|result| feedback_write_matched(result.matched_count))
                .map_err(unavailable),
            None => match records.insert_one(document).await {
                Ok(_) => Ok(true),
                Err(error) if is_duplicate_key(&error) => Ok(false),
                Err(error) => Err(unavailable(error)),
            },
        }
    }
    // formal: core — Return the details projected from the exact qualified row, otherwise the existing empty feedback value. | message_feedback::rules::feedback_read_scope
    pub async fn message_feedback(
        &self,
        owner: &SubjectId,
        agent: &AgentId,
        sequence: u64,
    ) -> Result<FeedbackDetails, AgentReadError> {
        Ok(self
            .load_feedback_record(owner, agent, sequence)
            .await?
            .map(|row| row.details)
            .unwrap_or_default())
    }

    // formal: core — Use the retained domain reason plan, then apply the proved reason replay, admission, write and readback decisions around the MongoDB operations. | message_feedback::rules::feedback_reason_attempt
    pub async fn set_message_feedback_reasons(
        &self,
        owner: &SubjectId,
        agent: &AgentId,
        sequence: u64,
        request: &FeedbackReasonRequest,
        writer_policy: &TaskExperiencePolicy,
    ) -> Result<FeedbackDetails, FeedbackReasonError> {
        let previous = self.load_feedback_record(owner, agent, sequence).await?;
        let current = previous
            .as_ref()
            .map(|row| row.details.clone())
            .unwrap_or_default();
        let next = current.with_reasons(request)?;
        match feedback_reason_attempt(current.version, next.version) {
            FeedbackReasonAttempt::Replay => return Ok(current),
            FeedbackReasonAttempt::Changed => {}
        }
        let writer_allows =
            writer_policy.allows_writer(owner, TaskExperienceWriter::FeedbackDetails);
        match feedback_reason_admission(writer_allows) {
            FeedbackReasonAdmission::Forbidden => return Err(AgentReadError::Forbidden.into()),
            FeedbackReasonAdmission::Write => {}
        }
        let applied = self
            .replace_feedback_record(
                owner,
                agent,
                sequence,
                previous.as_ref(),
                next.clone(),
                writer_policy,
            )
            .await?;
        match feedback_reason_write(applied) {
            FeedbackReasonWrite::ReturnProposed => return Ok(next),
            FeedbackReasonWrite::ReadStored => {}
        }
        let current = self.message_feedback(owner, agent, sequence).await?;
        let proposed = current.with_reasons(request)?;
        match feedback_reason_readback(current.version, proposed.version) {
            FeedbackReasonReadback::ReturnStored => Ok(current),
            FeedbackReasonReadback::Conflict => Err(FeedbackReasonError::Conflict),
        }
    }

    // formal: core — Execute the proved list query and qualify each decoded row with the proved sequence and reconstructed-key rules. | message_feedback::rules::feedback_list_query
    pub async fn list_message_feedback(
        &self,
        owner: &SubjectId,
        agent: &AgentId,
        after: u64,
        through: u64,
        limit: u16,
    ) -> Result<Vec<MessageFeedback>, AgentReadError> {
        let (filter, sort, limit) = list_query(owner, agent, after, through, limit);
        let rows: Vec<Document> = self
            .message_feedback_rows()
            .find(filter)
            .sort(sort)
            .limit(limit)
            .await
            .map_err(unavailable)?
            .try_collect()
            .await
            .map_err(unavailable)?;
        rows.into_iter()
            .map(|row| {
                let row = decode(row)?;
                let sequence = feedback_list_sequence(
                    owner.as_str(),
                    agent.as_str(),
                    DOCUMENT_SCHEMA_VERSION,
                    &row.subject(),
                )
                .ok_or_else(corrupt)?;
                let expected_key = identity(owner, agent, sequence)?;
                let vote = feedback_list_item(&expected_key, &row.id, row.details.vote)
                    .ok_or_else(corrupt)?;
                Ok(MessageFeedback { sequence, vote })
            })
            .collect()
    }

    // formal: core — Use the retained domain vote transition and follow the proved retry, changed-vote and replacement admission rules around the original MongoDB operations. | message_feedback::rules::feedback_vote_retry
    pub async fn set_message_feedback(
        &self,
        owner: &SubjectId,
        agent: &AgentId,
        sequence: u64,
        vote: Option<MessageVote>,
        writer_policy: &TaskExperiencePolicy,
    ) -> Result<(), AgentReadError> {
        let mut completed = 0;
        while let Some(attempt) = feedback_vote_retry(completed) {
            let previous = self.load_feedback_record(owner, agent, sequence).await?;
            let current = previous
                .as_ref()
                .map(|row| row.details.clone())
                .unwrap_or_default();
            let next = current.with_vote(vote)?;
            let requested = vote.map(StoredVote::from);
            match feedback_vote_attempt(current.vote.map(StoredVote::from), requested) {
                FeedbackVoteAttempt::Unchanged => return Ok(()),
                FeedbackVoteAttempt::ObserveAdmission => {}
            }
            // The predecessor cannot read a null vote. Closing admission must
            // neither create that shape nor delete/downgrade a retained row.
            if !feedback_vote_replacement(
                requested,
                writer_policy.allows_writer(owner, TaskExperienceWriter::FeedbackDetails),
                previous.as_ref().map(|row| row.expanded),
            ) {
                return Err(AgentReadError::Forbidden);
            }
            if self
                .replace_feedback_record(
                    owner,
                    agent,
                    sequence,
                    previous.as_ref(),
                    next,
                    writer_policy,
                )
                .await?
            {
                return Ok(());
            }
            completed = attempt;
        }
        Err(AgentReadError::Unavailable(
            "message feedback contention; retry the same vote".into(),
        ))
    }
}

impl From<MessageVote> for StoredVote {
    // formal: core — Carry the vote into the comparison. | Domain vote type | Name each vote once and let the rule choose the compared value. | message_feedback::rules::stored_vote
    fn from(vote: MessageVote) -> Self {
        let up = match vote {
            MessageVote::Up => true,
            MessageVote::Down => false,
        };
        rules::stored_vote(up)
    }
}

// formal: core — Encode the proved owner, Agent, sequence range, visible votes, sort and limit as BSON. | message_feedback::rules::feedback_list_query
pub fn list_query(
    owner: &SubjectId,
    agent: &AgentId,
    after: u64,
    through: u64,
    limit: u16,
) -> (Document, Document, i64) {
    let plan = feedback_list_query(owner.as_str(), agent.as_str(), after, through, limit);
    let filter = doc! {
        (plan.owner_field): plan.owner,
        (plan.agent_field): plan.agent,
        (plan.sequence_field): {
            (plan.after_operator): plan.after,
            (plan.through_operator): plan.through,
        },
        (plan.vote_field): {(plan.vote_operator): [plan.up, plan.down]},
    };
    (filter, doc! {(plan.sequence_field): plan.sort}, plan.limit)
}

// formal: core — Encode the proved identity, schema, version and predecessor vote filter as BSON. | message_feedback::rules::feedback_write_plan
pub fn replacement_filter(
    id: &str,
    previous: Option<FeedbackPredecessor<Option<MessageVote>>>,
) -> Result<Option<Document>, AgentReadError> {
    let plan = match feedback_write_plan(id, DOCUMENT_SCHEMA_VERSION, previous) {
        FeedbackWritePlan::Insert => return Ok(None),
        FeedbackWritePlan::InvalidVersion => return Err(corrupt()),
        FeedbackWritePlan::Replace(plan) => plan,
    };
    let mut filter = doc! {(plan.id_field): plan.id, (plan.schema_field): plan.schema};
    match plan.version {
        VersionFence::LegacyOrMissing {
            alternatives,
            zero,
            exists,
            present,
        } => {
            filter.insert(
                alternatives,
                vec![
                    doc! {(plan.version_field): zero},
                    doc! {(plan.version_field): {(exists): present}},
                ],
            );
        }
        VersionFence::Exact(version) => {
            filter.insert(plan.version_field, version);
        }
    }
    filter.insert(
        plan.vote_field,
        mongodb::bson::serialize_to_bson(&plan.vote).map_err(|_| corrupt())?,
    );
    Ok(Some(filter))
}

// formal: core — Read the proved detail fields from BSON and apply the proved shape decision to the original Serde record. | message_feedback::rules::feedback_detail_presence
fn decode(document: Document) -> Result<Record, AgentReadError> {
    let present = feedback_detail_fields().map(|field| document.contains_key(field));
    let expanded = feedback_detail_presence(present);
    let mut row: Record =
        mongodb::bson::deserialize_from_document(document).map_err(|_| corrupt())?;
    row.expanded = expanded;
    Ok(row)
}

// formal: core — Serialize the record and remove exactly the fields selected by the proved legacy encoding plan. | message_feedback::rules::feedback_legacy_encoding
fn encode(row: &Record) -> Result<Document, AgentReadError> {
    let mut document = mongodb::bson::serialize_to_document(row).map_err(|_| corrupt())?;
    if let Some(fields) = feedback_legacy_encoding(row.expanded) {
        for field in fields {
            document.remove(field);
        }
    }
    Ok(document)
}

// formal: core — Send the proved ordered identity tuple to the existing Serde and digest operation. | message_feedback::rules::feedback_identity_parts
fn identity(owner: &SubjectId, agent: &AgentId, sequence: u64) -> Result<String, AgentReadError> {
    layer2_core::profiles::content_digest(&feedback_identity_parts(owner, agent, sequence))
        .map_err(|_| corrupt())
}
// formal: no decision — Map any driver failure to the original fixed storage-unavailable error.
fn unavailable(_: mongodb::error::Error) -> AgentReadError {
    AgentReadError::Unavailable("message feedback storage unavailable".into())
}
// formal: no decision — Return the original fixed corrupt-record error.
fn corrupt() -> AgentReadError {
    AgentReadError::Corrupt("message feedback record is invalid".into())
}
