//! Settlement of a refused validation as the final answer of its creation request.

use layer2_core::{sandbox::store::CreationFence, SubjectId};
use mongodb::{
    bson::{doc, serialize_to_document, Document},
    error::Error,
    ClientSession, Collection,
};
use serde::{de::DeserializeOwned, Serialize};

use super::admission::finish;
use super::rules::{
    refusal_confirmation, refusal_evidence, refusal_work, validation_route, AdmissionFailure,
    CreationPeriod, CreationRefusal, FoundProof, RefusalSeen, RefusalWork, ValidationRoute,
};
use super::{read_record, read_snapshot, unavailable, CreationRequest, CreationRequests};
use crate::creation_publication::{refuse_validation, rules::settlement_attempt};
use crate::creation_startup::COLLECTION;
use crate::DOCUMENT_SCHEMA_VERSION;

/// A refusal code of the caller together with its stored text.
#[derive(Clone, Copy)]
pub struct StoredCode<Code> {
    pub code: Code,
    pub text: &'static str,
}

/// The stored refusal that a request must agree with.
struct AskedRefusal<'a, Code> {
    request: &'a CreationRequest<'a>,
    period: CreationPeriod<'a>,
    details: &'a Document,
    code: &'a StoredCode<Code>,
}

impl CreationRequests<'_> {
    pub async fn settle_validation<Code: DeserializeOwned + Serialize + PartialEq>(
        &self,
        enabled: bool,
        request: &CreationRequest<'_>,
        refusal: &(impl Serialize + Sync),
        code: StoredCode<Code>,
    ) -> Result<(), CreationRefusal> {
        let coverage = &self.coverage;
        let scope = self.scope(request);
        let route = validation_route(enabled, scope, request.period, coverage.epoch)?;
        let details = &serialize_to_document(refusal).map_err(unavailable)?;
        let code = &code;
        let asked = |period| AskedRefusal {
            request,
            period,
            details,
            code,
        };
        match route {
            ValidationRoute::Settle(period) => self.settle(&asked(period)).await,
            ValidationRoute::Confirm(period) => {
                let (snapshot, mut session) = read_snapshot(coverage.database).await?;
                let records = snapshot.collection(COLLECTION);
                let unsettled = CreationRefusal::Conflict;
                self.confirm(&records, &asked(period), unsettled, &mut session)
                    .await
            }
        }
    }

    async fn settle<Code: DeserializeOwned + Serialize + PartialEq>(
        &self,
        asked: &AskedRefusal<'_, Code>,
    ) -> Result<(), CreationRefusal> {
        let mut attempt = 0;
        while settlement_attempt(attempt) {
            let mut session = self.open().await?;
            let settled = self.settle_in_transaction(asked, &mut session).await;
            if finish(&mut session, settled).await?.is_some() {
                tracing::debug!(creation_proof = %asked.request.record_id, "Covered creation validation refusal confirmed");
                return Ok(());
            }
            attempt += 1;
        }
        Err(CreationRefusal::Unavailable)
    }

    async fn settle_in_transaction<Code: DeserializeOwned + Serialize + PartialEq>(
        &self,
        asked: &AskedRefusal<'_, Code>,
        session: &mut ClientSession,
    ) -> Result<(), AdmissionFailure<Error>> {
        let start = self
            .begin_in_transaction::<Code>(asked.request, session)
            .await?;
        match refusal_work(start)? {
            RefusalWork::Write(fence) => self.write_refusal(asked, &fence, session).await,
            RefusalWork::Confirm => {
                let unsettled = CreationRefusal::Unavailable;
                self.confirm(self.coverage.records, asked, unsettled, session)
                    .await?;
                Ok(())
            }
        }
    }

    async fn write_refusal<Code>(
        &self,
        asked: &AskedRefusal<'_, Code>,
        fence: &CreationFence,
        session: &mut ClientSession,
    ) -> Result<(), AdmissionFailure<Error>> {
        let (records, owner) = (self.coverage.records, asked.request.owner);
        let written = refuse_validation(records, owner, fence, asked.code.text, session).await?;
        refusal_evidence(RefusalSeen::Written(written))?;
        let details = refusal_details(asked, &fence.record_id, &fence.generation);
        records.insert_one(details).session(session).await?;
        Ok(())
    }

    async fn confirm<Code: DeserializeOwned + PartialEq>(
        &self,
        records: &Collection<Document>,
        asked: &AskedRefusal<'_, Code>,
        unsettled: CreationRefusal,
        session: &mut ClientSession,
    ) -> Result<(), CreationRefusal> {
        let row = read_record::<Code>(records, self, asked.request, asked.period, session).await?;
        let found = row.map(|row| FoundProof {
            ids: (row.record_id, row.generation),
            state: row.state,
            linked: row.operation_id.is_some(),
        });
        let (record, generation) =
            refusal_confirmation(found, unsettled, |code| *code == asked.code.code)?;
        let expected = refusal_details(asked, &record, &generation);
        self.confirm_details(records, asked.request.owner, &expected, session)
            .await
    }

    async fn confirm_details(
        &self,
        records: &Collection<Document>,
        owner: &SubjectId,
        expected: &Document,
        session: &mut ClientSession,
    ) -> Result<(), CreationRefusal> {
        let saved = records
            .find_one(doc! {"_id": expected.get("_id"), "owner": owner.as_str()})
            .max_time(self.coverage.io_budget)
            .session(session)
            .await
            .map_err(unavailable)?;
        refusal_evidence(RefusalSeen::Details(saved.as_ref() == Some(expected)))
    }
}

fn refusal_details<Code>(
    asked: &AskedRefusal<'_, Code>,
    record: &str,
    generation: &str,
) -> Document {
    // Keep the existing v1 proof row readable by older writers. The companion
    // row has the same owner erasure boundary as the proof.
    doc! {
        "_id": format!("validation:{record}"),
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "owner": asked.request.owner.as_str(),
        "identity": &asked.request.identity,
        "generation": generation,
        "problem": asked.details.clone(),
    }
}
