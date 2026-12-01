use super::*;
use layer2_core::sandbox_metrics::ReceiptQuery;

impl MeasuredLedger {
    /// Discover one existing window by point, then verify every retained revision
    /// of that window under the same snapshot. Current usage authority is checked
    /// by the caller in that snapshot.
    pub(crate) async fn receipt_at(
        &self,
        owner: &str,
        sandbox: &str,
        query: ReceiptQuery,
        session: &mut ClientSession,
    ) -> Result<Option<FrozenEvidence>, CaptureError> {
        let at = i64::try_from(query.at_ms).map_err(|_| CaptureError::Unavailable)?;
        let indexed = majority_collection::<Document>(
            &self.database,
            crate::store::migrations::measured_index::BATCHES,
        );
        let sources = [
            (&self.rows, 1, doc! {"window_seconds":at / 1000}),
            (
                &indexed,
                2,
                doc! {
                    "from_ms":{"$gte":at.saturating_sub(15 * 60 * 1000),"$lte":at},
                    "to_ms":{"$gt":at},
                },
            ),
        ];
        let mut initial = None;
        for (rows, version, mut filter) in sources {
            filter.insert("sandbox_id", sandbox);
            filter.insert("revision", 1_i64);
            let mut cursor = rows
                .find(filter)
                .limit(2)
                .max_time(Duration::from_secs(2))
                .read_concern(ReadConcern::snapshot())
                .session(&mut *session)
                .await
                .map_err(|_| CaptureError::Unavailable)?;
            while let Some(row) = cursor
                .next(&mut *session)
                .await
                .transpose()
                .map_err(|_| CaptureError::Unavailable)?
            {
                let entry = decode(&row)?;
                let scope = entry.scope();
                if row.get_i64("schema_version").ok() != Some(version)
                    || entry.revision() != 1
                    || scope.sandbox_id != sandbox
                    || !(scope.from_ms..scope.to_ms).contains(&query.at_ms)
                {
                    return Err(CaptureError::Corrupt);
                }
                if scope.owner_id == owner && initial.replace(entry).is_some() {
                    return Err(CaptureError::Corrupt);
                }
            }
        }
        let Some(initial) = initial else {
            return Ok(None);
        };
        let scope = initial.scope();
        let stream = scope.stream_id().map_err(|_| CaptureError::Corrupt)?;
        let (history, _) = self
            .history_at(&stream, scope, session, true, true)
            .await
            .map_err(super::super::indexed::store_error)?;
        Ok(history.into_iter().rev().find(|batch| {
            query
                .revision
                .is_none_or(|revision| batch.revision() == revision)
        }))
    }
}
