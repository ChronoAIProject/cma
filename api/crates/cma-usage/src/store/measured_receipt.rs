//! Discover a measured receipt and read its history under the caller's snapshot.
use crate::receipt_query_plan::{receipt_history_position, receipt_window_query};
use crate::receipt_window::{window_decision, IndexedWindow, ReceiptPoint, WindowDecision};
use crate::sandbox_metrics::{
    measured_evidence::batch::{EvidenceScope, FrozenEvidence},
    ReceiptQuery,
};
use futures_util::future::BoxFuture;
use mongodb::{
    bson::{doc, Document},
    options::ReadConcern,
    ClientSession, Collection,
};
use std::time::Duration;

/// The existing ledger provides its BSON decoder and history verifier.
pub trait MeasuredReceiptHistory: Sync {
    type Error: Send;

    fn unavailable() -> Self::Error;
    fn corrupt() -> Self::Error;
    fn decode(&self, row: &Document) -> Result<FrozenEvidence, Self::Error>;
    fn history<'a>(
        &'a self,
        stream: &'a str,
        scope: &'a EvidenceScope,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<Vec<FrozenEvidence>, Self::Error>>;
}

// formal: blocked — Read the measured receipt of one instant and its history in the snapshot of the caller. | MongoDB driver | receipt_window_query, window_decision and receipt_history_position decide. This function reads both collections with a two-row limit. | reporting_store_mongo::measured_receipt_reads_the_covering_window_and_refuses_two_rows
pub async fn measured_receipt_at<S: MeasuredReceiptHistory>(
    source: &S,
    legacy: &Collection<Document>,
    indexed: &Collection<Document>,
    owner: &str,
    sandbox: &str,
    query: ReceiptQuery,
    session: &mut ClientSession,
) -> Result<Option<FrozenEvidence>, S::Error> {
    let plan = receipt_window_query(query.at_ms).ok_or_else(S::unavailable)?;
    let sources = [
        (legacy, 1, doc! {"window_seconds":plan.legacy_second}),
        (
            indexed,
            2,
            doc! {
                "from_ms":{"$gte":plan.earliest_start_ms,"$lte":plan.point_ms},
                "to_ms":{"$gt":plan.point_ms},
            },
        ),
    ];
    let mut initial = None;
    for (rows, schema, mut filter) in sources {
        let point = ReceiptPoint {
            schema,
            sandbox,
            owner,
            at: query.at_ms,
        };
        filter.insert("sandbox_id", sandbox);
        filter.insert("revision", 1_i64);
        let mut cursor = rows
            .find(filter)
            .limit(2)
            .max_time(Duration::from_secs(2))
            .read_concern(ReadConcern::snapshot())
            .session(&mut *session)
            .await
            .map_err(|_| S::unavailable())?;
        while let Some(row) = cursor
            .next(&mut *session)
            .await
            .transpose()
            .map_err(|_| S::unavailable())?
        {
            let entry = source.decode(&row)?;
            let scope = entry.scope();
            let window = IndexedWindow {
                schema: row.get_i64("schema_version").ok(),
                revision: entry.revision(),
                sandbox: &scope.sandbox_id,
                owner: &scope.owner_id,
                start: scope.from_ms,
                end: scope.to_ms,
            };
            match window_decision(&window, &point, initial.is_some()) {
                WindowDecision::Corrupt => return Err(S::corrupt()),
                WindowDecision::OtherOwner => {}
                WindowDecision::Select => initial = Some(entry),
            }
        }
    }
    let Some(initial) = initial else {
        return Ok(None);
    };
    let scope = initial.scope();
    let stream = scope.stream_id().map_err(|_| S::corrupt())?;
    let history = source.history(&stream, scope, session).await?;
    let revisions: Vec<_> = history.iter().map(FrozenEvidence::revision).collect();
    Ok(receipt_history_position(&revisions, query.revision)
        .and_then(|position| history.into_iter().nth(position)))
}
