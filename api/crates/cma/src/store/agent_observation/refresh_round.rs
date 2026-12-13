use super::*;
use mongodb::options::{ReadConcern, ReadPreference};
use std::sync::atomic::{AtomicI64, Ordering};

impl MongoAgentObservation {
    pub(super) async fn allocate_refresh_round(
        &self,
        deadline: Instant,
    ) -> Result<i64, AgentReadError> {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.as_millis() == 0 {
            return Err(unavailable("observation refresh round timed out"));
        }
        // Registration is single-use. All handles for this process share one
        // sequence, including delayed reads crossing a handle replacement.
        static NEXT: AtomicI64 = AtomicI64::new(1);
        let round = NEXT
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
            .map_err(|_| unavailable("observation refresh round exhausted"))?;
        // Observe completed drains on the primary without queuing a write
        // against the same member document as the heartbeat.
        let read = self
            .members
            .find_one(doc! {
                "_id": &self.coordinator.instance_id,
                "draining": false,
                "protocol": i64::from(PROTOCOL_VERSION),
                "expires_at": {"$type": "date"},
                "$expr": {"$gt": ["$expires_at", "$$NOW"]},
            })
            .projection(doc! {"_id": 1})
            .selection_criteria(ReadPreference::Primary.into())
            .read_concern(ReadConcern::linearizable())
            .max_time(remaining);
        tokio::time::timeout_at(deadline, async { read.await })
            .await
            .map_err(|_| unavailable("observation refresh round timed out"))?
            .map_err(unavailable)?
            .ok_or_else(|| unavailable("observation member has expired"))?;
        Ok(round)
    }
}
