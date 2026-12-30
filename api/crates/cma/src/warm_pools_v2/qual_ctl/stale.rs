//! `record-reconcile-stale <arm_id>`: drive a held reconcile's ordinary record
//! write after its target retired, and report the tombstone around it.
//!
//! The command binds to a released FP5 arm. Its holder names the pool,
//! operation and fence, and FP5 captured that exact lease with the binding its
//! record named. Before any store write the target must exist, be Retired,
//! carry a strictly greater fence and hold no lease; a failed read or any
//! mismatch refuses. The command then calls `record_reconcile` once with the
//! original lease and binding, and answers with its real result and the whole
//! stored target before and after, as base64 BSON bytes with SHA-256 digests.
//! A released arm answers one invocation and expires unused after ten minutes.
//! The invocation consumes exactly the release it read, and only while that
//! release is unexpired, so a later release of the same arm id stays kept.
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use base64::{engine::general_purpose::STANDARD, Engine as _};
use cma_qualification::failpoint::WarmPoolPoint;
use cma_qualification::warm_pool::{WarmPoolArrival, MAX_ARMS};
use layer2_core::warm_pool::WarmPoolStatus;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio::time::Instant;

use super::{merged, refusal, Control, LOCK};
use crate::store::warm_pools_v2::MongoWarmPoolV2Store;
use crate::telemetry::evidence::Stamp;
use crate::warm_pools_v2::failpoints::fp5;
use crate::warm_pools_v2::ports::PoolStore;

const RELEASED_TTL: Duration = Duration::from_secs(600);

/// The stored target document as bytes.
#[async_trait::async_trait]
pub(crate) trait TargetBytes: Send + Sync {
    /// The document exactly as stored, or `None` when absent.
    async fn target_bytes(&self, pool_id: &str) -> Result<Option<Vec<u8>>, String>;
}

#[async_trait::async_trait]
impl TargetBytes for MongoWarmPoolV2Store {
    async fn target_bytes(&self, pool_id: &str) -> Result<Option<Vec<u8>>, String> {
        self.target_document_bytes(pool_id)
            .await
            .map_err(|error| error.to_string())
    }
}

/// The ordinary store, and the stored bytes of the target it writes.
#[derive(Clone)]
pub(crate) struct StaleRecordStore {
    pub(crate) store: Arc<dyn PoolStore>,
    pub(crate) bytes: Arc<dyn TargetBytes>,
}

/// A released FP5 arm with its holder, awaiting one invocation.
#[derive(Clone)]
pub(super) struct Released {
    arm_id: String,
    /// Distinguishes this release from every other kept by this process.
    seq: u64,
    selector: String,
    arrival: WarmPoolArrival,
    expires_at: Instant,
}

impl Control {
    /// Keep a released FP5 arm's holder for one `record-reconcile-stale`.
    pub(super) fn keep_released(&self, arm_id: &str, selector: &str, arrival: &WarmPoolArrival) {
        if arrival.point != WarmPoolPoint::ReconcileBeforeProviderWrite {
            return;
        }
        let now = Instant::now();
        let mut released = self.released.lock().expect(LOCK);
        released.retain(|kept| kept.expires_at > now && kept.arm_id != arm_id);
        if released.len() >= MAX_ARMS {
            released.remove(0);
        }
        released.push(Released {
            arm_id: arm_id.to_owned(),
            seq: self.next.fetch_add(1, Ordering::Relaxed),
            selector: selector.to_owned(),
            arrival: arrival.clone(),
            expires_at: now + RELEASED_TTL,
        });
    }

    /// The unexpired release now kept for `arm_id`.
    pub(super) fn released_arm(&self, arm_id: &str) -> Option<Released> {
        let now = Instant::now();
        self.released
            .lock()
            .expect(LOCK)
            .iter()
            .find(|kept| kept.arm_id == arm_id && kept.expires_at > now)
            .cloned()
    }

    /// Take exactly `holder`'s release for its one invocation. False when it
    /// was taken, expired or replaced by a later release of the same arm id;
    /// that later release stays kept for its own invocation.
    pub(super) fn consume_released(&self, holder: &Released) -> bool {
        let mut released = self.released.lock().expect(LOCK);
        // Sampled under the lock, so a caller delayed across expiry is refused.
        let now = Instant::now();
        let Some(index) = released.iter().position(|kept| {
            kept.arm_id == holder.arm_id && kept.seq == holder.seq && kept.expires_at > now
        }) else {
            return false;
        };
        released.remove(index);
        true
    }

    pub(super) async fn record_reconcile_stale(&self, arm_id: &str) -> Value {
        let Some(stale) = self.stale.clone() else {
            return refusal("this process serves no warm pool store to record through");
        };
        let Some(released) = self.released_arm(arm_id) else {
            return refusal("no released FP5 arm with this id awaits an invocation");
        };
        let arrival = &released.arrival;
        let (Some(pool_id), Some(op_id), Some(op_fence)) = (
            arrival.pool_id.as_deref(),
            arrival.op_id.as_deref(),
            arrival.op_fence,
        ) else {
            return refusal("the released holder names no pool operation");
        };
        let Some(captured) = fp5::captured(pool_id, op_id, op_fence) else {
            return refusal("FP5 captured no lease for the released holder");
        };
        let current = match stale.store.pool_target(pool_id).await {
            Ok(Some(current)) => current,
            Ok(None) => return refusal("the target is absent"),
            Err(error) => return refusal(&format!("the target read failed: {error}")),
        };
        if current.target.status != WarmPoolStatus::Retired {
            return refusal("the target is not retired");
        }
        if current.last_op_fence <= op_fence {
            return refusal("the target carries no fence greater than the held operation's");
        }
        if current.target.op_lease.is_some() {
            return refusal("the target holds a lease");
        }
        let before = match stale.bytes.target_bytes(pool_id).await {
            Ok(Some(bytes)) => bytes,
            Ok(None) => return refusal("the stored target is absent"),
            Err(error) => return refusal(&format!("the stored target read failed: {error}")),
        };
        if !self.consume_released(&released) {
            return refusal(
                "the released holder was already invoked, expired or replaced by a later \
                 release; nothing was recorded",
            );
        }
        let recorded = stale
            .store
            .record_reconcile(
                pool_id,
                &captured.lease,
                captured.binding.as_ref(),
                None,
                Stamp::now().at_ms,
            )
            .await;
        let after = stale.bytes.target_bytes(pool_id).await;
        let identical = matches!(&after, Ok(Some(bytes)) if *bytes == before);
        let after = match &after {
            Ok(Some(bytes)) => tombstone(bytes),
            Ok(None) => json!({ "absent": true }),
            Err(error) => json!({ "error": error }),
        };
        let view = json!({
            "arm_id": arm_id,
            "member": self.member(),
            "invocations": 1,
            "recorded": recorded.as_ref().ok(),
            "record_error": recorded.as_ref().err().map(ToString::to_string),
            "lease": captured.lease,
            "binding_pool_uid": captured.binding.as_ref().map(|binding| binding.uid.as_str()),
            "held_fence": op_fence,
            "current_status": current.target.status.as_str(),
            "current_last_op_fence": current.last_op_fence,
            "current_revision": current.revision,
            "tombstone_before": tombstone(&before),
            "tombstone_after": after,
            "tombstone_identical": identical,
        });
        merged(view, self.holder(&released.selector, arrival))
    }
}

/// Stored bytes, losslessly encoded, with their digest.
fn tombstone(bytes: &[u8]) -> Value {
    json!({
        "bson_base64": STANDARD.encode(bytes),
        "sha256": format!("{:x}", Sha256::digest(bytes)),
        "byte_length": bytes.len(),
    })
}
