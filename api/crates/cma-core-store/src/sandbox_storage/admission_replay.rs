//! Qualify the exact durable admission origin for replay.

use crate::CoreStore;
use futures_util::TryStreamExt;
use layer2_core::ids::SubjectId;
use layer2_core::sandbox::store::{SandboxAdmission, SandboxAdmissionReplay, SandboxStoreError};
use layer2_core::sandbox::{Sandbox, SandboxOrigin};
use mongodb::bson::{doc, Document};

const REPLAY_CANDIDATE_LIMIT: i64 = 2;
type WorkQuery = fn(Document) -> Document;
type Decoder = fn(&Document) -> Result<SandboxAdmissionReplay, SandboxStoreError>;

pub enum AdmissionReplayError {
    Domain(SandboxStoreError),
    Driver(mongodb::error::Error),
}

impl CoreStore {
    pub async fn replay_sandbox_admission_in(
        &self,
        admission: &SandboxAdmission,
        session: &mut mongodb::ClientSession,
        work_query: WorkQuery,
        decode: Decoder,
    ) -> Result<Option<Sandbox>, AdmissionReplayError> {
        let Some(filter) = admission_filter(admission) else {
            return Ok(None);
        };
        let mut cursor = self
            .sandboxes()
            .find(work_query(filter))
            .limit(REPLAY_CANDIDATE_LIMIT)
            .session(&mut *session)
            .await
            .map_err(AdmissionReplayError::Driver)?;
        let documents = cursor
            .stream(&mut *session)
            .try_collect::<Vec<_>>()
            .await
            .map_err(AdmissionReplayError::Driver)?;
        unique_origin_replay(documents, decode)
            .map_err(AdmissionReplayError::Domain)?
            .map(|replay| {
                classify_replay_record(admission, replay).map_err(AdmissionReplayError::Domain)
            })
            .transpose()
    }

    pub async fn read_sandbox_admission_replay(
        &self,
        admission: &SandboxAdmission,
        work_query: WorkQuery,
        decode: Decoder,
    ) -> Result<Option<Sandbox>, SandboxStoreError> {
        let Some(_) = admission.origin_key() else {
            return Ok(None);
        };
        self.read_sandbox_admission_origin(
            &admission.sandbox.owner,
            &admission.sandbox.origin,
            work_query,
            decode,
        )
        .await?
        .map(|replay| classify_replay_record(admission, replay))
        .transpose()
    }

    pub async fn read_sandbox_admission_origin(
        &self,
        owner: &SubjectId,
        origin: &SandboxOrigin,
        work_query: WorkQuery,
        decode: Decoder,
    ) -> Result<Option<SandboxAdmissionReplay>, SandboxStoreError> {
        let mut cursor = self
            .sandboxes()
            .find(work_query(origin_filter(owner.as_str(), origin).ok_or(
                SandboxStoreError::InvalidTransaction("manual origin has no replay identity"),
            )?))
            .limit(REPLAY_CANDIDATE_LIMIT)
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
        let mut documents = Vec::new();
        while let Some(document) = cursor
            .try_next()
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
        {
            documents.push(document);
        }
        unique_origin_replay(documents, decode)
    }
}

fn admission_filter(admission: &SandboxAdmission) -> Option<Document> {
    origin_filter(admission.sandbox.owner.as_str(), &admission.sandbox.origin)
}

pub fn origin_filter(owner: &str, origin: &SandboxOrigin) -> Option<Document> {
    let (kind, id) = origin.replay_key()?;
    let (query_field, record_field) = match origin {
        SandboxOrigin::Trigger { .. } => ("origin_launch_id", "record.origin.launch_id"),
        SandboxOrigin::Lifecycle { .. } => ("origin_operation_id", "record.origin.operation_id"),
        SandboxOrigin::Manual => return None,
    };
    Some(doc! {
        "$or": [
            { "owner": owner, "origin_type": kind, query_field: id },
            { "record.owner": owner, "record.origin.type": kind, record_field: id },
        ],
    })
}

pub fn unique_origin_replay(
    mut documents: Vec<Document>,
    decode: Decoder,
) -> Result<Option<SandboxAdmissionReplay>, SandboxStoreError> {
    if documents.len() > 1 {
        return Err(SandboxStoreError::Corrupt(
            "multiple sandboxes claim one admission origin".into(),
        ));
    }
    documents.pop().as_ref().map(decode).transpose()
}

fn classify_replay_record(
    admission: &SandboxAdmission,
    replay: SandboxAdmissionReplay,
) -> Result<Sandbox, SandboxStoreError> {
    if replay.admission_fingerprint == admission.admission_fingerprint {
        Ok(replay.sandbox)
    } else {
        Err(SandboxStoreError::SandboxOriginConflict)
    }
}
