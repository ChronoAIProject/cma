//! Admission of a creation request. The first admission writes one pending proof.

use cma_kit_mongo::{majority_collection, transactions::is_transient};
use layer2_core::sandbox::store::CreationFence;
use mongodb::{
    bson::{deserialize_from_document, doc, serialize_to_document, DateTime, Document},
    error::Error,
    ClientSession,
};
use serde::{de::DeserializeOwned, Serialize};

use super::lookup::owner_day_covered;
use super::rules::{
    admission_end, admission_lease, admission_period, admitted_operation, attempt_answer,
    own_bootstrap, AdmissionFailure, AdmissionSeen, AdmittedProof, AttemptEnd, CreationPeriod,
    CreationRefusal, CreationStart, CreationState, OriginalRequest,
};
use super::{
    asked_facts, read_record, unavailable, CreationRecord, CreationRequest, CreationRequests,
};
use crate::creation_publication::rules::settlement_attempt;
use crate::transaction_terminal::publication::{commit_transaction, start_transaction};
use crate::transaction_terminal::GuardedTerminal as _;
use crate::DOCUMENT_SCHEMA_VERSION;

type Failure = AdmissionFailure<Error>;
type Started = CreationStart<CreationFence>;

/// The first request of a stored lifecycle operation, as the store of the operations reads it.
pub struct AdmittedOperation {
    pub deployment: String,
    pub fence: CreationFence,
    /// The epoch and the day of the key together with the first payload.
    pub period: Option<(String, i64)>,
    pub identity: String,
    /// Whether the first payload differs from the asked one.
    pub payload_differs: Result<bool, CreationRefusal>,
}

impl From<CreationRefusal> for Failure {
    // formal: no decision — Keep a refusal as the failure of an admission.
    fn from(refusal: CreationRefusal) -> Self {
        Self::Refused(refusal)
    }
}

impl From<Error> for Failure {
    // formal: no decision — Keep a driver error as the failure of an admission.
    fn from(error: Error) -> Self {
        Self::Driver(error)
    }
}

// formal: blocked — Read the driver's label of a failed step. | MongoDB driver error | A refusal has no label. The rule decides what that means. | creation_requests::a_refusal_has_no_driver_label
#[doc(hidden)]
pub fn failure_label(failure: &AdmissionFailure<Error>) -> Option<bool> {
    match failure {
        AdmissionFailure::Refused(_) => None,
        AdmissionFailure::Driver(error) => Some(is_transient(error)),
    }
}

// formal: core — Commit the result of an attempt, or abort a failed one, and judge how it ended. | MongoDB driver | An abort that fails is unavailable before anything else. | creation_requests::rules::attempt_answer
pub(super) async fn finish<T>(
    session: &mut ClientSession,
    result: Result<T, Failure>,
) -> Result<Option<T>, CreationRefusal> {
    let end = match result {
        Ok(value) => AttemptEnd::Sent(value, commit_transaction(session).await),
        Err(failure) => {
            session.abort_guarded().await.map_err(unavailable)?;
            AttemptEnd::Failed {
                transient: failure_label(&failure),
                failure,
            }
        }
    };
    attempt_answer(end)
}

impl CreationRequests<'_> {
    // formal: blocked — Open a transaction on its own session. | MongoDB driver | No choice here. | creation_requests::a_lost_admission_is_repeated_four_times
    pub(super) async fn open(&self) -> Result<ClientSession, CreationRefusal> {
        let client = self.coverage.database.client();
        let mut session = client.start_session().await.map_err(unavailable)?;
        start_transaction(&mut session).await.map_err(unavailable)?;
        Ok(session)
    }

    // formal: core — Repeat a lost admission a bounded number of times. | MongoDB driver | An admission without a confirmed commit never gives a fence. | creation_publication::rules::settlement_attempt
    pub async fn begin<Code: DeserializeOwned + Serialize>(
        &self,
        request: &CreationRequest<'_>,
    ) -> Result<Started, CreationRefusal> {
        let mut attempt = 0;
        while settlement_attempt(attempt) {
            let mut session = self.open().await?;
            let started = self
                .begin_in_transaction::<Code>(request, &mut session)
                .await;
            if let Some(started) = finish(&mut session, started).await? {
                return Ok(started);
            }
            attempt += 1;
        }
        Err(CreationRefusal::Unavailable)
    }

    // formal: core — Admit a key of the configured epoch on the caller's session. | MongoDB driver | The reads and the new proof have their own rules. | creation_requests::rules::admission_period
    pub async fn begin_in_transaction<Code: DeserializeOwned + Serialize>(
        &self,
        request: &CreationRequest<'_>,
        session: &mut ClientSession,
    ) -> Result<Started, AdmissionFailure<Error>> {
        let Some(period) = admission_period(request.period, self.coverage.epoch)? else {
            return Ok(CreationStart::Closed);
        };
        match self.ended::<Code>(request, period, session).await? {
            Some(end) => Ok(end?),
            None => self.admit::<Code>(request, period, session).await,
        }
    }

    // formal: core — Read the proof, the account and its last deletion until one of them ends the admission. | MongoDB driver | The account is fenced before its deletion is read. | creation_requests::rules::admission_end
    async fn ended<Code: DeserializeOwned>(
        &self,
        request: &CreationRequest<'_>,
        period: CreationPeriod<'_>,
        session: &mut ClientSession,
    ) -> Result<Option<Result<Started, CreationRefusal>>, Failure> {
        let database = self.coverage.database;
        let proof =
            read_record::<Code>(self.coverage.records, self, request, period, session).await?;
        let end = admission_end(AdmissionSeen::Proof(proof.map(|row| row.operation_id)));
        if end.is_some() {
            return Ok(end);
        }
        let erasing = self
            .accounts
            .fence_subject_in_session(database, request.owner, session)
            .await?;
        let end = admission_end(AdmissionSeen::Account { erasing });
        if end.is_some() {
            return Ok(end);
        }
        let covered = owner_day_covered(database, self, request.owner, period.day, session).await?;
        Ok(admission_end(AdmissionSeen::OwnerDay { covered }))
    }

    // formal: core — Write the pending proof of a day that the certificate admits. | MongoDB driver and serde | The certificate counts the admission in the same transaction, and its clock separates the generations. | creation_requests::rules::admission_lease
    async fn admit<Code: Serialize>(
        &self,
        request: &CreationRequest<'_>,
        period: CreationPeriod<'_>,
        session: &mut ClientSession,
    ) -> Result<Started, Failure> {
        let clock = self.coverage.admit_day(period.day, session).await?;
        let Some(lease) = admission_lease(clock.map(DateTime::timestamp_millis)) else {
            return Ok(CreationStart::Closed);
        };
        let generation = self.generation(&request.record_id, lease.admitted_ms);
        let asked = asked_facts(request, period);
        let row = CreationRecord::<Code> {
            record_id: request.record_id.clone(),
            version: DOCUMENT_SCHEMA_VERSION,
            owner: request.owner.to_string(),
            deployment: self.coverage.deployment.to_owned(),
            operation: asked.operation.to_owned(),
            epoch: asked.epoch.to_owned(),
            day: asked.day,
            identity: asked.identity.to_owned(),
            generation: generation.clone(),
            lease_until: DateTime::from_millis(lease.until_ms),
            operation_id: None,
            state: CreationState::Pending,
        };
        let row = serialize_to_document(&row).map_err(unavailable)?;
        self.coverage
            .records
            .insert_one(row)
            .session(session)
            .await?;
        Ok(CreationStart::Acquired(CreationFence {
            record_id: request.record_id.clone(),
            generation,
            epoch: period.epoch.to_owned(),
            lifecycle_lease: None,
        }))
    }

    // formal: blocked — Name the generation of a proof by its id and the clock of its admission. | Hash function of the caller | The first 32 digits of the hash. No choice here. | creation_requests::the_first_admission_writes_one_pending_proof
    fn generation(&self, record_id: &str, admitted_ms: i64) -> String {
        // The elected proof stores its generation once. Use the admission
        // clock from the same transaction to separate successive incarnations.
        let clock = admitted_ms.to_string();
        let mut generation = (self.hash)(&["cma-creation-generation-v1", record_id, &clock]);
        generation.truncate(32);
        generation
    }

    // formal: core — Compare the first payload of an own bootstrap with the asked one. | MongoDB driver | Every other request has no lifecycle operation here. | creation_requests::rules::own_bootstrap
    pub async fn admitted_payload_differs<Code: DeserializeOwned>(
        &self,
        request: &CreationRequest<'_>,
        read: impl FnOnce(Document) -> Result<Option<AdmittedOperation>, CreationRefusal>,
    ) -> Result<bool, CreationRefusal> {
        if !own_bootstrap(self.scope(request)) {
            return Ok(false);
        }
        self.stored_payload_differs::<Code>(request, read).await
    }

    // formal: blocked — Read the proof of a bootstrap and then the operation that it names. | MongoDB driver and serde | Without a proof, a named operation or a stored operation there is no other payload. The comparison has its own rule. | creation_requests::an_operation_is_trusted_only_with_every_fact_of_its_proof
    async fn stored_payload_differs<Code: DeserializeOwned>(
        &self,
        request: &CreationRequest<'_>,
        read: impl FnOnce(Document) -> Result<Option<AdmittedOperation>, CreationRefusal>,
    ) -> Result<bool, CreationRefusal> {
        let coverage = &self.coverage;
        let filter = doc! {
            "_id": &request.record_id, "owner": request.owner.as_str(), "deployment": request.deployment,
            "operation": "agent_bootstrap", "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        };
        let proof = coverage.records.find_one(filter);
        let proof = proof.max_time(coverage.io_budget).await;
        let Some(proof) = proof.map_err(unavailable)? else {
            return Ok(false);
        };
        let proof: CreationRecord<Code> = deserialize_from_document(proof).map_err(unavailable)?;
        let Some(id) = proof.operation_id.as_deref() else {
            return Ok(false);
        };
        let filter = doc! {
            "_id": id, "owner": request.owner.as_str(), "key": request.key,
            "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        };
        let operations = majority_collection::<Document>(coverage.database, self.legacy.operations);
        let row = operations.find_one(filter).max_time(coverage.io_budget);
        let row = row.await.map_err(unavailable)?;
        match row.map(read).transpose()?.flatten() {
            Some(operation) => trusted_difference(request, &proof, id, operation),
            None => Ok(false),
        }
    }
}

// formal: core — Report another payload only from the operation of this proof. | Rust Result | An operation that is not trusted says nothing about the payload. | creation_requests::rules::admitted_operation
fn trusted_difference<Code>(
    request: &CreationRequest<'_>,
    proof: &CreationRecord<Code>,
    operation_id: &str,
    operation: AdmittedOperation,
) -> Result<bool, CreationRefusal> {
    let stored = AdmittedProof {
        record_id: &request.record_id,
        deployment: request.deployment,
        generation: &proof.generation,
        epoch: &proof.epoch,
        day: proof.day,
        operation_id,
        identity: &proof.identity,
    };
    let period = operation.period.as_ref();
    let original = OriginalRequest {
        deployment: &operation.deployment,
        record_id: &operation.fence.record_id,
        generation: &operation.fence.generation,
        epoch: &operation.fence.epoch,
        period: period.map(|(epoch, day)| CreationPeriod { epoch, day: *day }),
        identity: &operation.identity,
    };
    if admitted_operation(stored, original) {
        operation.payload_differs
    } else {
        Ok(false)
    }
}
