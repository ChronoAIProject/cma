//! Qualify the exact durable admission origin for replay.

use crate::CoreStore;
use futures_util::TryStreamExt;
use layer2_core::ids::SubjectId;
use layer2_core::sandbox::store::{SandboxAdmission, SandboxAdmissionReplay, SandboxStoreError};
use layer2_core::sandbox::{Sandbox, SandboxOrigin};
use mongodb::bson::{doc, Document};

pub mod rules;
use rules::{
    decode_unique_replay, origin_query, replay_fingerprint, replay_lookup_plan,
    required_replay_filter, unique_candidate, ReplayDecodeError, ReplayOrigin,
};

type WorkQuery = fn(Document) -> Document;
type Decoder = fn(&Document) -> Result<SandboxAdmissionReplay, SandboxStoreError>;

pub enum AdmissionReplayError {
    Domain(SandboxStoreError),
    Driver(mongodb::error::Error),
}

impl CoreStore {
    // formal: core — Read the checked origin and candidate limit using the supplied session, then apply exact replay classification. | MongoDB cursor and BSON decoder | Preserve driver errors before decoding and fingerprint validation. | rules::origin_query, rules::replay_lookup_plan, rules::decode_unique_replay, rules::replay_fingerprint
    pub async fn replay_sandbox_admission_in(
        &self,
        admission: &SandboxAdmission,
        session: &mut mongodb::ClientSession,
        work_query: WorkQuery,
        decode: Decoder,
    ) -> Result<Option<Sandbox>, AdmissionReplayError> {
        let Some(filter) =
            origin_filter(admission.sandbox.owner.as_str(), &admission.sandbox.origin)
        else {
            return Ok(None);
        };
        let (filter, limit) = replay_lookup_plan(work_query(filter));
        let mut cursor = self
            .sandboxes()
            .find(filter)
            .limit(limit)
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

    // formal: core — Read the original replay origin, then compare the original admission fingerprints. | MongoDB cursor and BSON decoder | An absent origin or row returns absence. | rules::origin_query, rules::replay_lookup_plan, rules::decode_unique_replay, rules::replay_fingerprint
    pub async fn read_sandbox_admission_replay(
        &self,
        admission: &SandboxAdmission,
        work_query: WorkQuery,
        decode: Decoder,
    ) -> Result<Option<Sandbox>, SandboxStoreError> {
        let Some(filter) =
            origin_filter(admission.sandbox.owner.as_str(), &admission.sandbox.origin)
        else {
            return Ok(None);
        };
        self.read_sandbox_admission_filter(filter, work_query, decode)
            .await?
            .map(|replay| classify_replay_record(admission, replay))
            .transpose()
    }

    // formal: core — Use the checked origin filter or the exact manual-origin refusal. | MongoDB cursor and BSON decoder | An invalid origin returns before the first read. | rules::origin_query, rules::required_replay_filter, rules::replay_lookup_plan, rules::decode_unique_replay
    pub async fn read_sandbox_admission_origin(
        &self,
        owner: &SubjectId,
        origin: &SandboxOrigin,
        work_query: WorkQuery,
        decode: Decoder,
    ) -> Result<Option<SandboxAdmissionReplay>, SandboxStoreError> {
        let filter = required_replay_filter(origin_filter(owner.as_str(), origin))
            .map_err(SandboxStoreError::InvalidTransaction)?;
        self.read_sandbox_admission_filter(filter, work_query, decode)
            .await
    }

    // formal: core — Read the original replay filter within the checked duplicate-detection limit and decode only a sole candidate. | MongoDB cursor and BSON decoder | Propagate the original cursor error before decoding. | rules::replay_lookup_plan, rules::unique_candidate, rules::decode_unique_replay
    async fn read_sandbox_admission_filter(
        &self,
        filter: Document,
        work_query: WorkQuery,
        decode: Decoder,
    ) -> Result<Option<SandboxAdmissionReplay>, SandboxStoreError> {
        let (filter, limit) = replay_lookup_plan(work_query(filter));
        let mut cursor = self
            .sandboxes()
            .find(filter)
            .limit(limit)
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

// formal: core — Project the existing origin and render the checked owner and both origin clauses. | BSON Document | Keep the exact index and embedded-record values. | rules::origin_query
pub fn origin_filter(owner: &str, origin: &SandboxOrigin) -> Option<Document> {
    let origin = match origin {
        SandboxOrigin::Manual => ReplayOrigin::Manual,
        SandboxOrigin::Trigger { launch_id } => ReplayOrigin::Trigger(launch_id),
        SandboxOrigin::Lifecycle { operation_id } => ReplayOrigin::Lifecycle(operation_id),
    };
    let plan = origin_query(owner, origin)?;
    Some(doc! {
        "$or": [
            { "owner": plan.owner, "origin_type": plan.kind, (plan.query_field): plan.id },
            { "record.owner": plan.owner, "record.origin.type": plan.kind, (plan.record_field): plan.id },
        ],
    })
}

// formal: core — Decode only the checked sole BSON document and retain its result or error. | BSON Document | Map ambiguous origin to the original corruption reason. | rules::unique_candidate, rules::decode_unique_replay
pub fn unique_origin_replay(
    documents: Vec<Document>,
    decode: Decoder,
) -> Result<Option<SandboxAdmissionReplay>, SandboxStoreError> {
    decode_unique_replay(unique_candidate(&documents), decode).map_err(|error| match error {
        ReplayDecodeError::Ambiguous => {
            SandboxStoreError::Corrupt("multiple sandboxes claim one admission origin".into())
        }
        ReplayDecodeError::Decode(original) => original,
    })
}

// formal: core — Return the original retained aggregate when the supplied replay fingerprints agree. | Layer 2 Sandbox | Map disagreement to the existing origin conflict. | rules::replay_fingerprint
fn classify_replay_record(
    admission: &SandboxAdmission,
    replay: SandboxAdmissionReplay,
) -> Result<Sandbox, SandboxStoreError> {
    replay_fingerprint(
        &replay.admission_fingerprint,
        &admission.admission_fingerprint,
        replay.sandbox,
    )
    .ok_or(SandboxStoreError::SandboxOriginConflict)
}
