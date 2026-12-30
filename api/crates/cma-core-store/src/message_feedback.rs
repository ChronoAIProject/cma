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

pub const COLLECTION: &str = "agent_message_feedback";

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

impl CoreStore {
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
        if let Some(row) = &row {
            if row.document_schema_version != DOCUMENT_SCHEMA_VERSION
                || row.owner != owner.as_str()
                || row.agent_id != agent.as_str()
                || u64::try_from(row.sequence).ok() != Some(sequence)
                || row.id != id
            {
                return Err(corrupt());
            }
        }
        Ok(row)
    }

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
            expanded: writer_policy.allows_writer(owner, TaskExperienceWriter::FeedbackDetails)
                || previous.is_some_and(|row| row.expanded),
        };
        let document = encode(&row)?;
        let records = self.message_feedback_rows();
        if let Some(previous) = previous {
            let version = i64::try_from(previous.details.version).map_err(|_| corrupt())?;
            let mut filter =
                doc! {"_id": &row.id, "document_schema_version": DOCUMENT_SCHEMA_VERSION};
            if version == 0 {
                filter.insert(
                    "$or",
                    vec![doc! {"version": 0}, doc! {"version": {"$exists": false}}],
                );
            } else {
                filter.insert("version", version);
            }
            filter.insert(
                "vote",
                mongodb::bson::serialize_to_bson(&previous.details.vote).map_err(|_| corrupt())?,
            );
            return records
                .replace_one(filter, &document)
                .await
                .map(|result| result.matched_count == 1)
                .map_err(unavailable);
        }
        match records.insert_one(document).await {
            Ok(_) => Ok(true),
            Err(error) if is_duplicate_key(&error) => Ok(false),
            Err(error) => Err(unavailable(error)),
        }
    }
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
        // Exact accepted requests remain replayable after admission closes.
        if next == current {
            return Ok(current);
        }
        if !writer_policy.allows_writer(owner, TaskExperienceWriter::FeedbackDetails) {
            return Err(AgentReadError::Forbidden.into());
        }
        if self
            .replace_feedback_record(
                owner,
                agent,
                sequence,
                previous.as_ref(),
                next.clone(),
                writer_policy,
            )
            .await?
        {
            return Ok(next);
        }
        let current = self.message_feedback(owner, agent, sequence).await?;
        if current.with_reasons(request)? == current {
            return Ok(current);
        }
        Err(FeedbackReasonError::Conflict)
    }

    pub async fn list_message_feedback(
        &self,
        owner: &SubjectId,
        agent: &AgentId,
        after: u64,
        through: u64,
        limit: u16,
    ) -> Result<Vec<MessageFeedback>, AgentReadError> {
        let after = i64::try_from(after).unwrap_or(i64::MAX);
        let through = i64::try_from(through).unwrap_or(i64::MAX);
        let rows: Vec<Document> = self.message_feedback_rows()
            .find(doc! {"owner": owner.as_str(), "agent_id": agent.as_str(), "sequence": {"$gt": after, "$lte": through}, "vote": {"$in": ["up", "down"]}})
            .sort(doc! {"sequence": 1})
            .limit(i64::from(limit))
            .await
            .map_err(unavailable)?
            .try_collect().await.map_err(unavailable)?;
        rows.into_iter()
            .map(|row| {
                let row = decode(row)?;
                if row.document_schema_version != DOCUMENT_SCHEMA_VERSION {
                    return Err(corrupt());
                }
                let sequence = u64::try_from(row.sequence).map_err(|_| corrupt())?;
                if sequence == 0
                    || row.owner != owner.as_str()
                    || row.agent_id != agent.as_str()
                    || row.id != identity(owner, agent, sequence)?
                {
                    return Err(corrupt());
                }
                Ok(MessageFeedback {
                    sequence,
                    vote: row.details.vote.ok_or_else(corrupt)?,
                })
            })
            .collect()
    }

    pub async fn set_message_feedback(
        &self,
        owner: &SubjectId,
        agent: &AgentId,
        sequence: u64,
        vote: Option<MessageVote>,
        writer_policy: &TaskExperiencePolicy,
    ) -> Result<(), AgentReadError> {
        for _attempt in 0..32 {
            let previous = self.load_feedback_record(owner, agent, sequence).await?;
            let current = previous
                .as_ref()
                .map(|row| row.details.clone())
                .unwrap_or_default();
            let next = current.with_vote(vote)?;
            // The predecessor cannot read a null vote. Closing admission must
            // neither create that shape nor delete/downgrade a retained row.
            if current != next
                && !writer_policy.allows_writer(owner, TaskExperienceWriter::FeedbackDetails)
                && (vote.is_none() || previous.as_ref().is_some_and(|row| row.expanded))
            {
                return Err(AgentReadError::Forbidden);
            }
            if current == next
                || self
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
        }
        Err(AgentReadError::Unavailable(
            "message feedback contention; retry the same vote".into(),
        ))
    }
}

const DETAIL_FIELDS: &[&str] = &[
    "version",
    "reasons",
    "comment",
    "updated_at",
    "last_request",
];

fn decode(document: Document) -> Result<Record, AgentReadError> {
    let expanded = DETAIL_FIELDS
        .iter()
        .any(|field| document.contains_key(*field));
    let mut row: Record =
        mongodb::bson::deserialize_from_document(document).map_err(|_| corrupt())?;
    row.expanded = expanded;
    Ok(row)
}

fn encode(row: &Record) -> Result<Document, AgentReadError> {
    let mut document = mongodb::bson::serialize_to_document(row).map_err(|_| corrupt())?;
    if !row.expanded {
        for field in DETAIL_FIELDS {
            document.remove(*field);
        }
    }
    Ok(document)
}

fn identity(owner: &SubjectId, agent: &AgentId, sequence: u64) -> Result<String, AgentReadError> {
    layer2_core::profiles::content_digest(&(owner, agent, sequence)).map_err(|_| corrupt())
}
fn unavailable(_: mongodb::error::Error) -> AgentReadError {
    AgentReadError::Unavailable("message feedback storage unavailable".into())
}
fn corrupt() -> AgentReadError {
    AgentReadError::Corrupt("message feedback record is invalid".into())
}
