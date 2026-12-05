//! MongoDB `PreparedBufferPort` adapter over `native_prepared_sandboxes` for `NativePreparedWorkerV2`.

use futures_util::TryStreamExt as _;
use layer2_core::{sandbox::WarmSandboxState, warm_pool::WarmPoolLane, SandboxId};
use mongodb::{
    bson::{doc, Bson, DateTime, Document},
    Collection,
};

use super::adapter_contract::DetachedHomeAuthority;
use crate::sandbox::native_prepared::worker_v2::{PreparedBufferPort, PreparedSlotSummary};
use crate::store::sandbox_mongo::MongoSandboxStore;

/// Durable prepared-buffer adapter reading and updating `native_prepared_sandboxes`.
#[derive(Clone)]
pub(crate) struct MongoPreparedBufferPort {
    native_prepared: Collection<Document>,
}

impl MongoPreparedBufferPort {
    pub(crate) fn for_sandbox_store(store: &MongoSandboxStore) -> Self {
        Self {
            native_prepared: store.native_prepared.clone(),
        }
    }
}

#[async_trait::async_trait]
impl PreparedBufferPort for MongoPreparedBufferPort {
    async fn list_lane_slots(
        &self,
        lane: WarmPoolLane,
    ) -> Result<Vec<PreparedSlotSummary>, String> {
        let channel = if lane.is_machine() {
            Bson::Boolean(true)
        } else {
            Bson::Document(doc! { "$ne": true })
        };
        let filter = doc! {
            "kind": "reservation",
            "machine": channel,
            "state": { "$in": ["preparing", "installing", "bootstrapping", "ready"] },
        };
        let mut cursor = self
            .native_prepared
            .find(filter)
            .await
            .map_err(|error| error.to_string())?;
        let mut slots = Vec::new();
        while let Some(doc) = cursor.try_next().await.map_err(|error| error.to_string())? {
            let Ok(id) = doc.get_str("_id") else {
                continue;
            };
            let Some(state) = doc.get_str("state").ok().and_then(parse_slot_state) else {
                continue;
            };
            let image = extract_slot_image(&doc).unwrap_or_default();
            slots.push(PreparedSlotSummary {
                sandbox_id: SandboxId(id.to_owned()),
                state,
                image,
            });
        }
        Ok(slots)
    }

    async fn mark_slot_retiring(
        &self,
        sandbox_id: &SandboxId,
        reason: &str,
    ) -> Result<(), String> {
        let now_ms = DateTime::now().timestamp_millis();
        self.native_prepared
            .update_one(
                doc! {
                    "_id": sandbox_id.as_str(),
                    "state": { "$in": ["preparing", "installing", "bootstrapping", "ready"] },
                },
                doc! {
                    "$set": {
                        "state": "retiring",
                        "retire_reason": reason,
                        "updated_at_ms": now_ms,
                    }
                },
            )
            .await
            .map(|_| ())
            .map_err(|error| error.to_string())
    }

    async fn record_claimed_slot(
        &self,
        lane: WarmPoolLane,
        sandbox_id: &SandboxId,
        image: &str,
        authority: &DetachedHomeAuthority,
    ) -> Result<(), String> {
        let now_ms = DateTime::now().timestamp_millis();
        let authority_doc =
            mongodb::bson::serialize_to_document(authority).map_err(|error| error.to_string())?;
        let mut row = doc! {
            "_id": sandbox_id.as_str(),
            "kind": "reservation",
            "state": "bootstrapping",
            "image": image,
            "warm_pool_v2_detached_authority": authority_doc,
            "created_at_ms": now_ms,
            "updated_at_ms": now_ms,
        };
        if lane.is_machine() {
            row.insert("machine", true);
        }
        self.native_prepared
            .insert_one(row)
            .await
            .map(|_| ())
            .map_err(|error| error.to_string())
    }
}

fn parse_slot_state(raw: &str) -> Option<WarmSandboxState> {
    match raw {
        "preparing" => Some(WarmSandboxState::Preparing),
        "installing" | "bootstrapping" => Some(WarmSandboxState::Bootstrapping),
        "ready" => Some(WarmSandboxState::Ready),
        _ => None,
    }
}

fn extract_slot_image(doc: &Document) -> Option<String> {
    if let Ok(image) = doc.get_str("image") {
        return Some(image.to_owned());
    }
    doc.get_document("record")
        .ok()
        .and_then(|record| record.get_document("payload").ok())
        .and_then(|payload| payload.get_document("plan").ok())
        .and_then(|plan| plan.get_str("runtime_version").ok())
        .map(str::to_owned)
}
