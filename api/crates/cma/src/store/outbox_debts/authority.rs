//! Durable evidence the production Outbox authorities read and fence.
//!
//! Home release reads the Sandbox's lasting allocation fence and keeps its
//! cleanup plan on the claimed debt row. Channel qualification reads the Bot
//! routes that the retirement seal captured and every other route that still
//! references the same connection.

use super::*;

use futures_util::StreamExt as _;
use layer3_adapter::agent_sandbox::NativePoolCleanup;
use mongodb::bson;

/// Sandbox states that can never allocate or adopt a home again.
/// `SandboxStatus::transition` admits no edge from them back to a provisioning
/// or running state, so the fence lasts after the read.
const FENCED_SANDBOX_STATUSES: [&str; 3] = ["failed", "retiring", "retired"];
const CHECKPOINTS: &str = "home_cleanup_checkpoints";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HomeAllocationFence {
    /// The exact owner's Sandbox is in a state that admits no further allocation.
    Fenced,
    /// The Sandbox can still allocate or adopt a home.
    Open,
    /// No Sandbox row with this id and owner exists.
    Missing,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CleanupCheckpoint {
    Durable(Box<NativePoolCleanup>),
    ClaimLost,
}

impl OutboxDebtStore {
    pub(crate) async fn home_allocation_fence(
        &self,
        sandbox_id: &str,
        owner: &SubjectId,
    ) -> Result<HomeAllocationFence, WriterError> {
        if owner.as_str() == layer2_core::warm_pool::SYSTEM_WARM_POOL_OWNER_ID {
            return self.prepared_home_allocation_fence(sandbox_id).await;
        }
        let Some(row) = self
            .sandboxes
            .find_one(doc! {"_id": sandbox_id, "owner": owner.as_str()})
            .projection(doc! {"status": 1})
            .await?
        else {
            return Ok(HomeAllocationFence::Missing);
        };
        Ok(
            if FENCED_SANDBOX_STATUSES.contains(&string(&row, "status")?) {
                HomeAllocationFence::Fenced
            } else {
                HomeAllocationFence::Open
            },
        )
    }

    /// Keep the first durable cleanup plan for an effect across lost replies and
    /// claim handoff. A plan advances only from the exact plan stored before it,
    /// and only while this claim is still the row's current unexpired claim.
    pub(crate) async fn checkpoint_home_cleanup(
        &self,
        claim: &ClaimToken,
        effect: &str,
        prior: &NativePoolCleanup,
        observed: &NativePoolCleanup,
    ) -> Result<CleanupCheckpoint, WriterError> {
        nonempty(effect)?;
        let claimed = claim_filter(claim)?;
        let Some(row) = self.rows.find_one(claimed.clone()).await? else {
            return Ok(CleanupCheckpoint::ClaimLost);
        };
        let stored = stored_checkpoint(&row, effect)?;
        if let Some(stored) = &stored {
            if stored != prior {
                return Ok(CleanupCheckpoint::Durable(Box::new(stored.clone())));
            }
            if stored == observed {
                return Ok(CleanupCheckpoint::Durable(Box::new(observed.clone())));
            }
        }
        let plan = encode(observed)?;
        let mut filter = claimed;
        let mut change = Document::new();
        let operator = match stored {
            Some(stored) => {
                filter.insert(
                    CHECKPOINTS,
                    doc! {"$elemMatch": {"effect": effect, "plan": encode(&stored)?}},
                );
                change.insert(format!("{CHECKPOINTS}.$.plan"), plan);
                "$set"
            }
            None => {
                filter.insert(format!("{CHECKPOINTS}.effect"), doc! {"$ne": effect});
                change.insert(CHECKPOINTS, doc! {"effect": effect, "plan": plan});
                "$push"
            }
        };
        let mut update = Document::new();
        update.insert(operator, change);
        let changed = self.rows.update_one(filter, update).await?;
        Ok(if changed.matched_count == 1 {
            CleanupCheckpoint::Durable(Box::new(observed.clone()))
        } else {
            CleanupCheckpoint::ClaimLost
        })
    }

    /// Record exact physical home release on a `failed` Sandbox once its
    /// `home_storage_release` debt settles so owner physical-slot accounting
    /// reclaims the deleted home without mutating the validated model record.
    pub(super) async fn mark_failed_home_released(
        &self,
        tx: Option<&mut ClientSession>,
        effect: &Document,
    ) -> Result<(), WriterError> {
        if effect.get_str("kind").ok() != Some(CompensationDebtKind::HomeStorageRelease.as_str()) {
            return Ok(());
        }
        let (Ok(sandbox_id), Ok(owner_id)) =
            (effect.get_str("sandbox_id"), effect.get_str("owner_id"))
        else {
            return Ok(());
        };
        let filter = doc! {
            "_id": sandbox_id,
            "owner": owner_id,
            "status": "failed",
            "retired_at": Bson::Null,
        };
        let update = doc! { "$set": { "op_home_released": true } };
        if let Some(session) = tx {
            let _ = self
                .sandboxes
                .update_one(filter, update)
                .session(session)
                .await?;
        } else {
            let _ = self.sandboxes.update_one(filter, update).await?;
        }
        Ok(())
    }
}

pub(super) fn claim_filter(claim: &ClaimToken) -> Result<Document, WriterError> {
    let acquired = claim
        .stored_effect
        .get("claim")
        .cloned()
        .ok_or(WriterError::Invalid("missing acquired claim"))?;
    Ok(doc! {
        "_id": &claim.debt_key, "status": PENDING.as_str(),
        "claim_revision": signed(claim.revision)?,
        "claim.member": &claim.member,
        "claim.expires_at_ms": claim.expires_at_ms,
        "$expr": {"$and": [
            {"$eq": ["$claim", {"$literal": acquired}]},
            {"$gt": ["$claim.expires_at_ms", {"$toLong": "$$NOW"}]},
        ]},
    })
}

fn stored_checkpoint(
    row: &Document,
    effect: &str,
) -> Result<Option<NativePoolCleanup>, WriterError> {
    let Some(entries) = row.get(CHECKPOINTS) else {
        return Ok(None);
    };
    let entries = entries
        .as_array()
        .ok_or(WriterError::Invalid("home cleanup checkpoints"))?;
    let mut found = None;
    for entry in entries {
        let entry = entry
            .as_document()
            .ok_or(WriterError::Invalid("home cleanup checkpoint"))?;
        if string(entry, "effect")? != effect {
            continue;
        }
        if found.is_some() {
            return Err(WriterError::Invalid("duplicate home cleanup checkpoint"));
        }
        let plan = entry
            .get_document("plan")
            .map_err(|_| WriterError::Invalid("home cleanup plan"))?;
        found = Some(decode(plan)?);
    }
    Ok(found)
}

/// One stored Bot route that a channel debt names, read without a session.
#[derive(Debug, Clone)]
pub(crate) struct StoredChannelRoute {
    pub bot: layer2_core::bots::Bot,
    /// The route's current channel revision of the same channel, connection
    /// and binding. It equals the debt target unless the route advanced.
    pub current: UnbindTarget,
}

#[derive(Clone)]
pub(crate) struct ChannelRouteStore {
    bots: Collection<Document>,
}

impl MongoSandboxStore {
    pub(crate) fn channel_routes(&self) -> ChannelRouteStore {
        let database = self.client.database(&self.agents.namespace().db);
        ChannelRouteStore {
            bots: cma_am_mongo_primitives::majority_collection(&database, "bots"),
        }
    }
}

impl ChannelRouteStore {
    /// Read the single Bot row of this owner whose route names the exact
    /// channel, connection and binding. Deleted Bots keep their owner evidence.
    pub(crate) async fn route(
        &self,
        owner: &SubjectId,
        target: &UnbindTarget,
    ) -> Result<Option<StoredChannelRoute>, WriterError> {
        let mut rows = self
            .bots
            .find(doc! {
                "owner": owner.as_str(),
                "bot.request.connection_ref": &target.connection_ref,
                "bot.resources.channel.channel_id": &target.channel_id,
                "bot.resources.channel.binding_id": &target.binding_id,
            })
            .limit(2)
            .await?;
        let mut found = None;
        while let Some(row) = rows.next().await.transpose()? {
            if found.is_some() {
                return Err(WriterError::Invalid("duplicate stored channel route"));
            }
            found = Some(row);
        }
        let Some(row) = found else {
            return Ok(None);
        };
        let bot: layer2_core::bots::Bot = bson::deserialize_from_bson(
            row.get("bot")
                .cloned()
                .ok_or(WriterError::Invalid("stored Bot"))?,
        )
        .map_err(|_| WriterError::Invalid("stored Bot"))?;
        let channel = bot
            .resources
            .channel
            .as_ref()
            .ok_or(WriterError::Invalid("stored Bot channel"))?;
        if row.get_str("owner").ok() != Some(owner.as_str())
            || bot.owner != *owner
            || bot.request.connection_ref.as_deref() != Some(target.connection_ref.as_str())
            || channel.channel_id != target.channel_id
            || channel.binding_id != target.binding_id
        {
            return Err(WriterError::Invalid("stored channel route identity"));
        }
        let current = UnbindTarget {
            version: channel.version,
            ..target.clone()
        };
        Ok(Some(StoredChannelRoute { bot, current }))
    }

    /// A connection is shared while any live Bot of the same owner outside the
    /// retiring bindings still references it, including one still being created.
    pub(crate) async fn connection_shared(
        &self,
        owner: &SubjectId,
        connection_ref: &str,
        retiring_bindings: &[String],
    ) -> Result<bool, WriterError> {
        Ok(self
            .bots
            .find_one(doc! {
                "owner": owner.as_str(),
                "deleted": false,
                "bot.state": {"$ne": "deleted"},
                "bot.request.connection_ref": connection_ref,
                "bot.resources.channel.binding_id": {"$nin": retiring_bindings.to_vec()},
            })
            .projection(doc! {"_id": 1})
            .await?
            .is_some())
    }
}
