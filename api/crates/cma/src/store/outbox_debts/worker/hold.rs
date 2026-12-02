//! An explicitly authorized operator resumes a debt held outside automatic
//! discovery.

use super::*;

impl OutboxDebtStore {
    /// Reopen one held debt under the claim revision its hold committed. The
    /// debt keeps its key, payload and fence, and its next attempt is ordinary.
    /// A stale revision, a live claim or a repeated resume changes nothing.
    pub(crate) async fn resume_held(
        &self,
        debt_key: &str,
        claim_revision: u64,
        operator: &SubjectId,
        now_ms: i64,
    ) -> Result<WriteDisposition, WriterError> {
        nonempty(debt_key)?;
        nonempty(operator.as_str())?;
        let changed = self
            .rows
            .update_one(
                doc! {
                    "_id": debt_key, "status": PENDING.as_str(),
                    "hold": {"$exists": true}, "claim": {"$exists": false},
                    "claim_revision": signed(claim_revision)?,
                },
                doc! {
                    "$set": {
                        "next_attempt_at_ms": now_ms,
                        "hold_release": {"by": operator.as_str(), "at_ms": now_ms},
                    },
                    "$unset": {"hold": "", "last_error": ""},
                },
            )
            .await?;
        Ok(if changed.matched_count == 1 {
            WriteDisposition::Applied(PENDING)
        } else {
            WriteDisposition::Superseded
        })
    }
}
