//! Lookup of the durable answer to one creation request.

use layer2_core::{account_deletion::subject_hash, seconds_from_rfc3339, SubjectId};
use mongodb::{
    bson::{doc, DateTime, Document},
    ClientSession, Database,
};
use serde::de::DeserializeOwned;

use super::rules::{
    absence_gap, direct_progress, lookup_route, operation_progress, owner_day, proof_answer,
    AbsenceSeen, CreationOutcome, CreationPeriod, CreationRefusal, LookupFacts, LookupRoute,
    ProofAnswer, ProofRow,
};
use super::{
    read_record, read_snapshot, status_row, unavailable, CreationRecord, CreationRequest,
    CreationRequests,
};
use crate::creation_legacy::{LegacyOutcome, LegacyRefusal, LegacyRequest};
use crate::creation_startup::COLLECTION;
use crate::DOCUMENT_SCHEMA_VERSION;

impl<Code> From<LegacyOutcome> for CreationOutcome<Code> {
    // formal: blocked — Give the answer of the old rows in the words of a proof. | Rust String | The same three answers with the same values. No choice here. | creation_requests::the_old_rows_answer_in_the_same_words
    fn from(outcome: LegacyOutcome) -> Self {
        match outcome {
            LegacyOutcome::Gap(gap) => Self::Unknown(gap),
            LegacyOutcome::InProgress { operation_id } => Self::InProgress { operation_id },
            LegacyOutcome::Created {
                reference,
                sandbox_id,
                operation_id,
            } => Self::Created {
                generation: reference,
                sandbox_id,
                operation_id,
            },
        }
    }
}

impl From<LegacyRefusal> for CreationRefusal {
    // formal: blocked — Give a refusal of the old rows in the words of a proof. | Rust enum | The same two refusals. No choice here. | creation_requests::the_old_rows_answer_in_the_same_words
    fn from(refusal: LegacyRefusal) -> Self {
        match refusal {
            LegacyRefusal::Unavailable => Self::Unavailable,
            LegacyRefusal::Conflict => Self::Conflict,
        }
    }
}

impl CreationRequests<'_> {
    // formal: core — Answer a request from its proof, or from the old rows, in one snapshot. | MongoDB driver | Both places have their own rules. | creation_requests::rules::lookup_route
    pub async fn lookup<Code: DeserializeOwned>(
        &self,
        request: &CreationRequest<'_>,
        asked: LegacyRequest<'_>,
    ) -> Result<CreationOutcome<Code>, CreationRefusal> {
        let (snapshot, mut session) = read_snapshot(self.coverage.database).await?;
        match lookup_route(request.period)? {
            LookupRoute::Legacy => {
                let outcome = self.legacy.resolve(&snapshot, asked, &mut session).await?;
                Ok(outcome.into())
            }
            LookupRoute::Proof(period) => {
                self.lookup_proof(&snapshot, request, period, asked, &mut session)
                    .await
            }
        }
    }

    // formal: blocked — Answer from the stored proof, or from the closed days when there is none. | MongoDB driver | Only the presence of the row decides here. Both answers have their own rules. | creation_requests::absence_needs_a_closed_day_and_no_later_deletion
    async fn lookup_proof<Code: DeserializeOwned>(
        &self,
        snapshot: &Database,
        request: &CreationRequest<'_>,
        period: CreationPeriod<'_>,
        asked: LegacyRequest<'_>,
        session: &mut ClientSession,
    ) -> Result<CreationOutcome<Code>, CreationRefusal> {
        let records = snapshot.collection(COLLECTION);
        let row = read_record::<Code>(&records, self, request, period, session).await?;
        match row {
            Some(row) => {
                self.stored_answer(snapshot, request, row, asked, session)
                    .await
            }
            None => {
                self.absent(snapshot, request.owner, period, asked, session)
                    .await
            }
        }
    }

    // formal: core — Publish the stored answer, or follow the progress of a pending proof. | MongoDB driver and system clock | The operation of a linked proof and the lease of a direct one have their own rules. | creation_requests::rules::proof_answer
    async fn stored_answer<Code>(
        &self,
        snapshot: &Database,
        request: &CreationRequest<'_>,
        row: CreationRecord<Code>,
        asked: LegacyRequest<'_>,
        session: &mut ClientSession,
    ) -> Result<CreationOutcome<Code>, CreationRefusal> {
        let lookup = LookupFacts {
            operation: request.operation,
            claim: asked.claim_id,
            requested: asked.operation_id,
            epoch: &row.epoch,
            configured: self.coverage.epoch,
        };
        let proof = ProofRow {
            generation: row.generation,
            operation_id: row.operation_id,
            state: row.state,
        };
        match proof_answer(proof, lookup)? {
            ProofAnswer::Final(outcome) => Ok(outcome),
            ProofAnswer::Linked(id) => {
                self.linked_progress(snapshot, request.owner, id, session)
                    .await
            }
            ProofAnswer::Direct => Ok(lease_progress(row.lease_until)),
        }
    }

    // formal: core — Read the progress of the operation that a pending proof names. | MongoDB driver | Only the operation of the same owner is read. | creation_requests::rules::operation_progress
    async fn linked_progress<Code>(
        &self,
        snapshot: &Database,
        owner: &SubjectId,
        id: String,
        session: &mut ClientSession,
    ) -> Result<CreationOutcome<Code>, CreationRefusal> {
        let row = snapshot
            .collection::<Document>(self.legacy.operations)
            .find_one(doc! {"_id": &id, "owner": owner.as_str()})
            .projection(doc! {"status":1,"document_schema_version":1})
            .max_time(self.coverage.io_budget)
            .session(session)
            .await
            .map_err(unavailable)?;
        operation_progress(row.as_ref().map(status_row), DOCUMENT_SCHEMA_VERSION, id)
    }

    // formal: core — Answer that a request was never received only from a closed day without a later deletion. | MongoDB driver | The first open question ends the reads. | creation_requests::rules::absence_gap
    async fn absent<Code>(
        &self,
        snapshot: &Database,
        owner: &SubjectId,
        period: CreationPeriod<'_>,
        asked: LegacyRequest<'_>,
        session: &mut ClientSession,
    ) -> Result<CreationOutcome<Code>, CreationRefusal> {
        let (claim, operation) = (asked.claim_id, asked.operation_id);
        if let Some(gap) = absence_gap(AbsenceSeen::Asked { claim, operation }) {
            return Ok(CreationOutcome::Unknown(gap));
        }
        let records = snapshot.collection(COLLECTION);
        let closed = self
            .coverage
            .is_closed(&records, period.epoch, period.day, session)
            .await
            .map_err(unavailable)?;
        if let Some(gap) = absence_gap(AbsenceSeen::Day { closed }) {
            return Ok(CreationOutcome::Unknown(gap));
        }
        let covered = owner_day_covered(snapshot, self, owner, period.day, session).await?;
        if let Some(gap) = absence_gap(AbsenceSeen::OwnerDay { covered }) {
            return Ok(CreationOutcome::Unknown(gap));
        }
        Ok(CreationOutcome::NeverReceived {
            epoch: period.epoch.to_owned(),
            day: period.day,
        })
    }
}

// formal: core — Compare the lease of a pending proof with the clock of this process. | BSON DateTime and system clock | The clock is read once, after the proof. | creation_requests::rules::direct_progress
fn lease_progress<Code>(lease_until: DateTime) -> CreationOutcome<Code> {
    let now = DateTime::now();
    direct_progress(lease_until.timestamp_millis(), now.timestamp_millis())
}

// formal: core — Compare the day of a key with the last deletion of its owner. | MongoDB driver and layer2_core::seconds_from_rfc3339 | Deletions are stored under the hash of the owner. | creation_requests::rules::owner_day
pub(super) async fn owner_day_covered(
    database: &Database,
    requests: &CreationRequests<'_>,
    owner: &SubjectId,
    day: i64,
    session: &mut ClientSession,
) -> Result<bool, CreationRefusal> {
    let row = database
        .collection::<Document>(requests.deletions)
        .find_one(doc! {"subject_hash":subject_hash(owner)})
        .sort(doc! {"requested_at":-1})
        .projection(doc! {"requested_at":1,"status":1,"document_schema_version":1})
        .max_time(requests.coverage.io_budget)
        .session(session)
        .await
        .map_err(unavailable)?;
    let row = row.as_ref();
    owner_day(row.map(status_row), DOCUMENT_SCHEMA_VERSION, day, || {
        seconds_from_rfc3339(row?.get_str("requested_at").ok()?)
    })
}

#[cfg(test)]
mod tests {
    use crate::creation_evidence::valid_sandbox_id;

    #[test]
    fn sandbox_id_is_an_exact_ascii_namespace_with_an_inclusive_suffix_limit() {
        assert!(valid_sandbox_id("sbx_Az09_-"));
        assert!(valid_sandbox_id(&format!("sbx_{}", "a".repeat(64))));
        for invalid in ["", "sbx_", "SBX_a", "sbx_é", "sbx_a/b", "sbx_a\n"] {
            assert!(!valid_sandbox_id(invalid), "{invalid:?}");
        }
        assert!(!valid_sandbox_id(&format!("sbx_{}", "a".repeat(65))));
    }
}
