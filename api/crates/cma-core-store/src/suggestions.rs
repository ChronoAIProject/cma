use cma_kit_mongo::{read_record, record_bson};
use layer2_core::sandbox::{agent_io::AnswerContext, suggestions::*, AgentReadError};
use layer2_core::{AgentId, SubjectId};
use mongodb::{
    bson::{doc, Document},
    options::IndexOptions,
    ClientSession, IndexModel,
};

use crate::{CoreStore, DOCUMENT_SCHEMA_VERSION};

pub mod parent;
pub mod rules;

use rules::{
    suggestion_document_coordinates, suggestion_lookup, suggestion_scope_matches, SuggestionScope,
};

pub(crate) const COLLECTION: &str = "agent_suggestions";

// formal: no decision — Construct the three fixed suggestion index definitions and their existing options.
pub fn indexes() -> [IndexModel; 3] {
    [
        IndexModel::builder()
            .keys(doc! {"owner":1,"agent_id":1,"answer_sequence":1,"version":1})
            .options(
                IndexOptions::builder()
                    .unique(true)
                    .name("suggestion_answer_version".to_string())
                    .build(),
            )
            .build(),
        IndexModel::builder()
            .keys(doc! {"version":1,"status":1,"created_at_ms":1,"_id":1})
            .build(),
        IndexModel::builder()
            .keys(doc! {"version":1,"status":1,"deadline_ms":1})
            .build(),
    ]
}

// formal: no decision — Return the existing fixed, content-free persistence error.
pub fn unavailable(_: impl std::fmt::Debug) -> AgentReadError {
    AgentReadError::Unavailable("suggestion persistence unavailable".into())
}

// formal: blocked — BSON and Serde encode the record and its proved original signed coordinates. | suggestions::rules::suggestion_document_coordinates
pub fn document(work: &SuggestionWork) -> Result<Document, AgentReadError> {
    let coordinates = suggestion_document_coordinates(
        work.scope.answer_sequence,
        work.created_at_ms,
        work.deadline_ms,
    );
    Ok(doc! {
        "_id": &work.id, "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "owner": work.owner.as_str(), "agent_id": work.agent_id.as_str(),
        "answer_sequence": coordinates.answer, "version": &work.strategy_version,
        "status": mongodb::bson::serialize_to_bson(&work.status).map_err(unavailable)?,
        "created_at_ms": coordinates.created_at_ms,
        "deadline_ms": coordinates.deadline_ms,
        "record": record_bson(work).map_err(unavailable)?,
    })
}

// formal: blocked — BSON and Serde decode, re-encode and compare the full original Document before the proved AnswerContext admission rule. | suggestions::rules::suggestion_document_coordinates | cma_sandbox_domain::answer_context::answer_context_coordinates_valid
pub fn decode(row: &Document) -> Result<SuggestionWork, AgentReadError> {
    let work: SuggestionWork = read_record(row, DOCUMENT_SCHEMA_VERSION).map_err(unavailable)?;
    if &document(&work)? != row {
        return Err(unavailable("inconsistent suggestion identity"));
    }
    work.scope.validate().map_err(unavailable)?;
    Ok(work)
}

impl From<&AnswerContext> for SuggestionScope {
    // formal: no decision — Copy both coordinates from the same requested or retained scope.
    fn from(scope: &AnswerContext) -> Self {
        let AnswerContext {
            turn_sequence,
            answer_sequence,
        } = *scope;
        Self {
            turn: turn_sequence,
            answer: answer_sequence,
        }
    }
}

// formal: core — Encode the verified owner, Agent, answer and strategy lookup using MongoDB BSON. | suggestions::rules::suggestion_lookup
pub fn lookup_filter(owner: &SubjectId, agent: &AgentId, scope: &AnswerContext) -> Document {
    let lookup = suggestion_lookup(
        owner.as_str(),
        agent.as_str(),
        scope.into(),
        STRATEGY_VERSION,
    );
    doc! {
        (lookup.owner_field): lookup.owner,
        (lookup.agent_field): lookup.agent,
        (lookup.answer_field): lookup.answer,
        (lookup.strategy_field): lookup.strategy,
    }
}

impl CoreStore {
    // formal: blocked — MongoDB Collection and ClientSession perform the lookup and decode the optional row; the retained and requested scope must match exactly. | suggestions::rules::suggestion_lookup | suggestions::rules::suggestion_scope_matches
    pub async fn read_suggestion_work(
        &self,
        owner: &SubjectId,
        agent: &AgentId,
        scope: &AnswerContext,
        session: &mut ClientSession,
    ) -> Result<Option<SuggestionWork>, AgentReadError> {
        let Some(row) = self
            .suggestion_rows()
            .find_one(lookup_filter(owner, agent, scope))
            .session(session)
            .await
            .map_err(unavailable)?
        else {
            return Ok(None);
        };
        let work = decode(&row)?;
        if !suggestion_scope_matches((&work.scope).into(), scope.into()) {
            return Err(AgentReadError::NotFound);
        }
        Ok(Some(work))
    }
}
