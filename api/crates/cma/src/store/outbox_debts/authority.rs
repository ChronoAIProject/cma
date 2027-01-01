//! Durable evidence the production Outbox authorities read and fence.
//!
//! Home release reads the Sandbox's lasting allocation fence and keeps its
//! cleanup plan on the claimed debt row. Channel qualification reads the Bot
//! routes that the retirement seal captured and every other route that still
//! references the same connection.

use super::*;
use cma_core_store::outbox_authority_storage::{self as evidence, HeldDebtClaim};
use cma_sandbox_ops::outbox_authority_rules::{
    channel_route_identity, outbox_checkpoint_action, outbox_home_fenced, CleanupCheckpointAction,
};
use cma_sandbox_ops::outbox_custody_rules::custody_write_matched;
use cma_sandbox_ops::outbox_debt_write_rules::{home_allocation_record, HomeAllocationRecord};

use layer3_adapter::agent_sandbox::NativePoolCleanup;
use mongodb::bson;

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
    /// A Failed, Retiring or Retired Sandbox can never allocate or adopt a home
    /// again. `SandboxStatus::transition` admits no edge from them back to a
    /// provisioning or running state, so the fence lasts after the read.
    // formal: blocked — Read the record of the owner's Home that outbox_debt_write_rules::home_allocation_record chooses. | MongoDB driver | The driver call is outside the proof. | composition::outbox::tests::production_outbox_settles_home_channel_and_credential_debts
    pub(crate) async fn home_allocation_fence(
        &self,
        sandbox_id: &str,
        owner: &SubjectId,
    ) -> Result<HomeAllocationFence, WriterError> {
        let pool = layer2_core::warm_pool::SYSTEM_WARM_POOL_OWNER_ID;
        match home_allocation_record(owner.as_str(), pool) {
            HomeAllocationRecord::PreparedHome => {
                return self.prepared_home_allocation_fence(sandbox_id).await;
            }
            HomeAllocationRecord::OwnSandbox => {}
        }
        let Some(row) =
            evidence::read_sandbox_status(&self.sandboxes, sandbox_id, owner.as_str()).await?
        else {
            return Ok(HomeAllocationFence::Missing);
        };
        Ok(if outbox_home_fenced(string(&row, "status")?) {
            HomeAllocationFence::Fenced
        } else {
            HomeAllocationFence::Open
        })
    }

    /// Keep the first durable cleanup plan for an effect across lost replies and
    /// claim handoff. A plan advances only from the exact plan stored before it,
    /// and only while this claim is still the row's current unexpired claim.
    // formal: blocked — Keep the first stored plan and advance it only as outbox_authority_rules::outbox_checkpoint_action decides. | MongoDB driver | The driver call is outside the proof. | composition::outbox::tests::production_outbox_settles_home_channel_and_credential_debts
    pub(crate) async fn checkpoint_home_cleanup(
        &self,
        claim: &ClaimToken,
        effect: &str,
        prior: &NativePoolCleanup,
        observed: &NativePoolCleanup,
    ) -> Result<CleanupCheckpoint, WriterError> {
        nonempty(effect)?;
        let claimed = claim_filter(claim)?;
        let Some(row) = evidence::read_held_debt(&self.rows, claimed.clone()).await? else {
            return Ok(CleanupCheckpoint::ClaimLost);
        };
        let stored = evidence::stored_cleanup_plan(
            &row,
            effect,
            |entry| string(entry, "effect"),
            decode::<NativePoolCleanup>,
        )?;
        let action = outbox_checkpoint_action(
            stored
                .as_ref()
                .map(|stored| (stored == prior, stored == observed)),
        );
        match action {
            CleanupCheckpointAction::RetainStored => {
                return Ok(CleanupCheckpoint::Durable(Box::new(
                    stored.expect("stored checkpoint"),
                )));
            }
            CleanupCheckpointAction::RetainObserved => {
                return Ok(CleanupCheckpoint::Durable(Box::new(observed.clone())));
            }
            CleanupCheckpointAction::Insert | CleanupCheckpointAction::Replace => (),
        }
        let plan = encode(observed)?;
        let stored = stored.as_ref().map(encode).transpose()?;
        let (filter, update) = evidence::cleanup_plan_write(claimed, effect, stored, plan);
        let matched = evidence::write_held_debt(&self.rows, filter, update).await?;
        Ok(if custody_write_matched(matched) {
            CleanupCheckpoint::Durable(Box::new(observed.clone()))
        } else {
            CleanupCheckpoint::ClaimLost
        })
    }
}

// formal: blocked — Encode the exact claim that this member holds. | BSON boundary | The stored document is outside the proof. | store::outbox_debts::authority::tests::the_claim_filter_names_the_whole_acquired_claim
fn claim_filter(claim: &ClaimToken) -> Result<Document, WriterError> {
    let acquired = claim
        .stored_effect
        .get("claim")
        .cloned()
        .ok_or(WriterError::Invalid("missing acquired claim"))?;
    Ok(evidence::held_claim_filter(HeldDebtClaim {
        debt_key: &claim.debt_key,
        revision: signed(claim.revision)?,
        member: &claim.member,
        expires_at_ms: claim.expires_at_ms,
        acquired,
    }))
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
    // formal: no decision — Open the Bot rows on the same database with majority reads.
    pub(crate) fn channel_routes(&self) -> ChannelRouteStore {
        let database = self.client.database(&self.agents.namespace().db);
        ChannelRouteStore {
            bots: crate::store::durability::majority_collection(&database, "bots"),
        }
    }
}

impl ChannelRouteStore {
    /// Read the single Bot row of this owner whose route names the exact
    /// channel, connection and binding. Deleted Bots keep their owner evidence.
    // formal: blocked — Read the single Bot row and compare its exact route through outbox_authority_rules::channel_route_identity. | MongoDB driver | The driver call is outside the proof. | composition::outbox::tests::production_outbox_settles_home_channel_and_credential_debts
    pub(crate) async fn route(
        &self,
        owner: &SubjectId,
        target: &UnbindTarget,
    ) -> Result<Option<StoredChannelRoute>, WriterError> {
        let Some(row) = evidence::read_channel_bot(
            &self.bots,
            owner.as_str(),
            &target.connection_ref,
            &target.channel_id,
            &target.binding_id,
        )
        .await?
        else {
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
        if !channel_route_identity(
            row.get_str("owner").ok() == Some(owner.as_str()),
            bot.owner == *owner,
            bot.request.connection_ref.as_deref() == Some(target.connection_ref.as_str()),
            channel.channel_id == target.channel_id,
            channel.binding_id == target.binding_id,
        ) {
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
    // formal: no decision — Forward the read of any other live Bot on the connection.
    pub(crate) async fn connection_shared(
        &self,
        owner: &SubjectId,
        connection_ref: &str,
        retiring_bindings: &[String],
    ) -> Result<bool, WriterError> {
        evidence::connection_shared(
            &self.bots,
            owner.as_str(),
            connection_ref,
            retiring_bindings,
        )
        .await
    }
}

#[cfg(test)]
#[path = "authority_tests.rs"]
mod tests;
