use cma_kit_mongo::{read_record, record_bson};
use layer2_core::sandbox::{agent_io::AnswerContext, suggestions::*, AgentReadError};
use layer2_core::{AgentId, SubjectId};
use mongodb::{
    bson::{doc, Document},
    options::IndexOptions,
    ClientSession, IndexModel,
};

use crate::{CoreStore, DOCUMENT_SCHEMA_VERSION};

pub(crate) const COLLECTION: &str = "agent_suggestions";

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

pub fn unavailable(_: impl std::fmt::Debug) -> AgentReadError {
    AgentReadError::Unavailable("suggestion persistence unavailable".into())
}

pub fn document(work: &SuggestionWork) -> Result<Document, AgentReadError> {
    Ok(doc! {
        "_id": &work.id, "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "owner": work.owner.as_str(), "agent_id": work.agent_id.as_str(),
        "answer_sequence": work.scope.answer_sequence as i64, "version": &work.strategy_version,
        "status": mongodb::bson::serialize_to_bson(&work.status).map_err(unavailable)?,
        "created_at_ms": work.created_at_ms as i64,
        "deadline_ms": work.deadline_ms.map(|value| value as i64),
        "record": record_bson(work).map_err(unavailable)?,
    })
}

pub fn decode(row: &Document) -> Result<SuggestionWork, AgentReadError> {
    let work: SuggestionWork = read_record(row, DOCUMENT_SCHEMA_VERSION).map_err(unavailable)?;
    if &document(&work)? != row {
        return Err(unavailable("inconsistent suggestion identity"));
    }
    work.scope.validate().map_err(unavailable)?;
    Ok(work)
}

impl CoreStore {
    pub async fn read_suggestion_work(
        &self,
        owner: &SubjectId,
        agent: &AgentId,
        scope: &AnswerContext,
        session: &mut ClientSession,
    ) -> Result<Option<SuggestionWork>, AgentReadError> {
        let Some(row) = self.suggestion_rows().find_one(doc! {
            "owner": owner.as_str(), "agent_id": agent.as_str(), "answer_sequence": scope.answer_sequence as i64,
            "version": STRATEGY_VERSION,
        }).session(session).await.map_err(unavailable)? else {
            return Ok(None);
        };
        let work = decode(&row)?;
        if &work.scope != scope {
            return Err(AgentReadError::NotFound);
        }
        Ok(Some(work))
    }
}
