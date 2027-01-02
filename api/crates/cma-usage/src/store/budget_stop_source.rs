//! Plain STOP hints and authoritative retained stop receipt readback.

use std::future::Future;

use cma_types::{AgentId, SubjectId};
use mongodb::bson::{doc, Document};
use mongodb::Collection;

use crate::budget::{
    BudgetError, BudgetPolicy, BudgetStop, OwnerBudget, PlatformBudgetPolicy, PlatformPeriodLedger,
};
use crate::budget_parent::{turn_key, TurnRecord};
use crate::budget_period_storage::PeriodState;
use crate::budget_stop_authority_rules::budget_stop_receipt_reason;
use crate::budget_stop_source_rules::{
    budget_stop_active_turn, budget_stop_missing_parent, budget_stop_owner_exhausted,
    budget_stop_parent, budget_stop_receipt_key, budget_stop_root_closed, platform_stop_seed,
    BudgetStopAgentFields, BudgetStopSettingsFields, StopParentEvidence,
};

pub type BudgetStopAgent = BudgetStopAgentFields<AgentId, SubjectId>;
pub type BudgetStopSettings = BudgetStopSettingsFields<PlatformBudgetPolicy, BudgetPolicy>;

pub struct BudgetStopReadStore<'a, Note, Cached, Remember> {
    pub settings: &'a Collection<Document>,
    pub rows: &'a Collection<Document>,
    pub note_enabled: Note,
    pub cached_stop: Cached,
    pub remember_stop: Remember,
    pub schema_version: i64,
}

pub struct BudgetStopReadCodec<E> {
    pub decode_settings:
        fn(&Document, Option<&SubjectId>) -> Result<BudgetStopSettings, BudgetError>,
    pub decode_period: fn(&Document) -> Result<PlatformPeriodLedger, E>,
    pub decode_reason: fn(&Document) -> Result<BudgetError, E>,
    pub decode_turn: fn(&Document) -> Result<TurnRecord, E>,
    pub decode_owner: fn(&Document) -> Result<OwnerBudget, E>,
    pub period_key: fn(u64) -> String,
    pub owner_key: fn(&SubjectId) -> String,
}

// formal: core — Apply the actual MongoDB read and settings decode outcome to the scheduling hint. | budget_stop_source_rules::platform_stop_seed
pub async fn seed_platform_enabled_hint(
    settings: &Collection<Document>,
    note_enabled: impl FnOnce(bool),
    decode: fn(&Document, Option<&SubjectId>) -> Result<BudgetStopSettings, BudgetError>,
) {
    let read = settings
        .find_one(doc! {"_id": "platform"})
        .await
        .map_err(|_| ())
        .and_then(|row| {
            row.as_ref()
                .map(|document| {
                    decode(document, None)
                        .map(|settings| settings.platform)
                        .map_err(|_| ())
                })
                .transpose()
        });
    if let Some(enabled) = platform_stop_seed(read) {
        note_enabled(enabled);
    }
}

impl<Note, Cached, Remember> BudgetStopReadStore<'_, Note, Cached, Remember>
where
    Note: Fn(bool),
    Cached: Fn(&str) -> Option<bool>,
    Remember: Fn(String, bool),
{
    // formal: core — Read and decode only the original root, retaining its exact STOP evidence as a hint. | budget_stop_source_rules::budget_stop_root_closed
    async fn platform_stopped<E>(
        &self,
        codec: &BudgetStopReadCodec<E>,
        platform: Option<&PlatformBudgetPolicy>,
    ) -> Result<bool, BudgetError> {
        (self.note_enabled)(platform.is_some());
        let Some(platform) = platform else {
            return Ok(false);
        };
        let key = (codec.period_key)(platform.period_bounds()?.0);
        if let Some(closed) = (self.cached_stop)(&key) {
            return Ok(closed);
        }
        let state = self
            .rows
            .find_one(doc! {"_id": &key})
            .await
            .map_err(|_| BudgetError::Unavailable)?
            .as_ref()
            .map(|document| PeriodState::root(document, &codec.period_key, codec.decode_period))
            .transpose()
            .map_err(|_| BudgetError::Unavailable)?;
        let closed =
            budget_stop_root_closed(state.as_ref().map(|state| state.ledger.closures.as_slice()));
        (self.remember_stop)(key, closed);
        Ok(closed)
    }

    // formal: core — Keep the original durable settings read and update only the accepted presence hint. | budget_stop_source_rules::platform_stop_seed
    async fn current_budget_settings<E>(
        &self,
        codec: &BudgetStopReadCodec<E>,
        owner: &SubjectId,
    ) -> Result<Option<BudgetStopSettings>, BudgetError> {
        let row = self
            .settings
            .find_one(doc! {"_id": "platform"})
            .await
            .map_err(|_| BudgetError::Unavailable)?;
        let read = row
            .as_ref()
            .map(|document| (codec.decode_settings)(document, Some(owner)))
            .transpose();
        let hint = platform_stop_seed(
            read.as_ref()
                .map(|row| row.as_ref().map(|settings| settings.platform.as_ref())),
        );
        if let Some(enabled) = hint {
            (self.note_enabled)(enabled);
        }
        read
    }

    // formal: core — Use the actual owner, Agent, turn and current cap after the original fenced platform check. | budget_stop_source_rules::budget_stop_parent
    async fn current_stop<E>(
        &self,
        codec: &BudgetStopReadCodec<E>,
        agent: &BudgetStopAgent,
        turn: u64,
        now: u64,
        stop_key: &str,
        authorize_platform_stop: impl AsyncFnOnce(&str) -> Result<bool, BudgetError>,
    ) -> Result<Option<BudgetError>, BudgetError> {
        let settings = self.current_budget_settings(codec, &agent.owner).await?;
        if self
            .platform_stopped(
                codec,
                settings.as_ref().and_then(|row| row.platform.as_ref()),
            )
            .await?
        {
            if let Some(reason) =
                budget_stop_receipt_reason(authorize_platform_stop(stop_key).await?)
            {
                return Ok(Some(reason));
            }
        }
        let policy = settings.and_then(|row| row.owner);
        let row = self
            .rows
            .find_one(doc! {"_id": turn_key(&agent.id, turn)})
            .await
            .map_err(|_| BudgetError::Unavailable)?;
        let Some(row) = row else {
            return Ok(budget_stop_missing_parent(policy.as_ref()));
        };
        let mut record = (codec.decode_turn)(&row).map_err(|_| BudgetError::Unavailable)?;
        if !budget_stop_parent(
            StopParentEvidence {
                agent: record.agent_id.as_str(),
                owner: record.owner.as_str(),
                turn: record.turn_sequence,
                settled: record.reservation.settled,
            },
            agent.id.as_str(),
            agent.owner.as_str(),
            turn,
        ) {
            return Ok(Some(BudgetError::Unavailable));
        }
        if let Some(reason) = record.reservation.stop_reason(now) {
            return Ok(Some(reason));
        }
        if let Some(policy) = &policy {
            if let Err(reason) = record.reservation.revalidate(policy) {
                return Ok(Some(reason));
            }
            if let Some(reason) = record.reservation.stop_reason(now) {
                return Ok(Some(reason));
            }
            let document = self
                .rows
                .find_one(doc! {"_id": (codec.owner_key)(&agent.owner)})
                .await
                .map_err(|_| BudgetError::Unavailable)?
                .ok_or(BudgetError::Unavailable)?;
            let mut owner =
                (codec.decode_owner)(&document).map_err(|_| BudgetError::Unavailable)?;
            owner.advance(policy, now)?;
            if budget_stop_owner_exhausted(owner.spent, owner.reserved, policy.owner_day_limit) {
                return Ok(Some(BudgetError::OwnerExhausted));
            }
        }
        Ok(None)
    }

    // formal: core — Use the actual Agent generation and active turn before any receipt read or insert. | budget_stop_source_rules::budget_stop_active_turn
    pub async fn stop_requested<E, A>(
        &self,
        codec: BudgetStopReadCodec<E>,
        requested_generation: u64,
        now: u64,
        agent: A,
        authorize_platform_stop: impl AsyncFnOnce(&str) -> Result<bool, BudgetError>,
    ) -> Result<Option<BudgetStop>, BudgetError>
    where
        A: Future<Output = Result<Option<BudgetStopAgent>, BudgetError>>,
    {
        let agent = agent.await?.ok_or(BudgetError::Unavailable)?;
        let Some(turn) = budget_stop_active_turn(
            agent.runtime_generation,
            requested_generation,
            agent.active_turn,
        ) else {
            return Ok(None);
        };
        let key = budget_stop_receipt_key(agent.id.as_str(), &turn.to_string());
        let prior = self
            .rows
            .find_one(doc! {"_id": &key})
            .await
            .map_err(|_| BudgetError::Unavailable)?;
        let reason = match prior {
            Some(document) => {
                Some((codec.decode_reason)(&document).map_err(|_| BudgetError::Unavailable)?)
            }
            None => {
                self.current_stop(&codec, &agent, turn, now, &key, authorize_platform_stop)
                    .await?
            }
        };
        let Some(reason) = reason else {
            return Ok(None);
        };
        let record =
            mongodb::bson::serialize_to_bson(&reason).map_err(|_| BudgetError::Unavailable)?;
        self.rows
            .update_one(
                doc! {"_id": &key},
                doc! {"$setOnInsert": {
                    "document_schema_version": self.schema_version, "record": record,
                }},
            )
            .upsert(true)
            .await
            .map_err(|_| BudgetError::Unavailable)?;
        let document = self
            .rows
            .find_one(doc! {"_id": &key})
            .await
            .map_err(|_| BudgetError::Unavailable)?
            .ok_or(BudgetError::Unavailable)?;
        let reason = (codec.decode_reason)(&document).map_err(|_| BudgetError::Unavailable)?;
        Ok(Some(BudgetStop {
            agent_id: agent.id,
            runtime_generation: requested_generation,
            turn_sequence: turn,
            reason,
        }))
    }
}
