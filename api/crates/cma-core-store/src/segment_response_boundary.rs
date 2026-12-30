//! Plan and validate the indexed boundary lookup for a segmented response.

use std::future::Future;

use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::bson::{doc, Document};

pub mod rules;

use rules::BoundaryScan;

// formal: core — Execute at most one BSON range query and check its returned coordinate. | segment_response_boundary::rules::coordinate
pub async fn read_boundary<F: Future<Output = Result<Option<Document>, SandboxStoreError>>>(
    plan: BoundaryScan,
    agent_id: &str,
    read: impl FnOnce(Document) -> F,
) -> Result<Option<u64>, SandboxStoreError> {
    let (turn, through) = match plan {
        BoundaryScan::Exhausted => return Ok(None),
        BoundaryScan::TurnOutsideBson => {
            return Err(SandboxStoreError::Corrupt(
                "response turn exceeds the BSON integer range".into(),
            ));
        }
        BoundaryScan::BoundaryOutsideBson => {
            return Err(SandboxStoreError::Corrupt(
                "response boundary exceeds the BSON integer range".into(),
            ));
        }
        BoundaryScan::Read { turn, through } => (turn, through),
    };
    let filter = doc! {
        "agent_id": agent_id,
        "seq": { "$gt": turn, "$lte": through },
        "record.kind.type": "turn_started",
    };
    let Some(row) = read(filter).await? else {
        return Ok(None);
    };
    rules::coordinate(turn as u64, through as u64, row.get_i64("seq").ok())
        .map(Some)
        .ok_or(SandboxStoreError::SequenceConflict)
}
