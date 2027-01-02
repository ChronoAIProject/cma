//! Supply the existing Agent, policy, clock and guarded MongoDB operations.

use crate::store::agents::read_agent;
use crate::store::sandbox_mongo::{
    commit_transaction, is_confirmed_body_retry, start_transaction, TRANSACTION_ATTEMPTS,
};
use crate::store::transaction_terminal::GuardedTerminal as _;
use cma_usage::budget_request_rules::request_id_admitted;
use cma_usage::budget_requests::{
    self as usage, RequestAgentEvidence, RequestBudgetCodec, RequestBudgetRow,
    RequestBudgetTransaction, RequestReserveCollections, RequestReservePorts,
    RequestSettlementPorts, RequestTransactionFailure,
};
use futures_util::future::BoxFuture;
use layer2_core::admission::AdmissionCause;
use layer2_core::budget::{
    BudgetError, ModelRequest, RequestBudget, RequestHold, RequestScope, RequestUsage,
};
use layer2_core::sandbox::{store::SandboxStoreError, Agent};
use mongodb::ClientSession;

use super::period::{admit_liability, fenced_snapshot, require_unbudgeted, PolicySnapshot};
use super::stop_authority::platform_stop_commit_outcome;
use super::{decode, domain, owner_budget, owner_budget_key, save, ApplyError, MongoSandboxStore};

// formal: core — Keep the test clock override and parse the original runtime clock with the proved RFC3339 reader. | cma_types::clock::seconds_from_rfc3339
fn now(_store: &MongoSandboxStore) -> Result<u64, BudgetError> {
    #[cfg(test)]
    if let Some(clock) = &_store.request_budget_clock {
        return Ok(clock.load(std::sync::atomic::Ordering::SeqCst));
    }
    layer2_core::seconds_from_rfc3339(&layer2_core::now_rfc3339()).ok_or(BudgetError::Unavailable)
}

// formal: no decision — Bind the existing record decoders, key formatter and error constructors.
fn request_codec() -> RequestBudgetCodec<ApplyError> {
    RequestBudgetCodec {
        decode_hold: decode,
        decode_turn: decode,
        decode_owner: decode,
        owner_key: owner_budget_key,
        budget_error: domain,
        driver_error: ApplyError::Driver,
    }
}

// formal: blocked — Read the MongoDB labels through the proved body_retry classifier and preserve the original budget refusal. | unknown_request_commit_never_returns_another_send_permit
fn request_error(error: ApplyError) -> RequestTransactionFailure {
    match error {
        ApplyError::Domain(SandboxStoreError::Budget(reason)) => {
            RequestTransactionFailure::Refused(reason)
        }
        ApplyError::Driver(error) => {
            if is_confirmed_body_retry(&error) {
                RequestTransactionFailure::Retry
            } else {
                RequestTransactionFailure::Refused(BudgetError::Unavailable)
            }
        }
        _ => RequestTransactionFailure::Refused(BudgetError::Unavailable),
    }
}

impl MongoSandboxStore {
    // formal: core — Supply the existing MongoDB session, contention and guarded terminal hooks. | cma_usage::budget_transition_rules::budget_transition_commit_result
    async fn run_request_transaction<C, T>(
        &self,
        context: &C,
        body: impl for<'a> FnMut(
            &'a C,
            &'a mut ClientSession,
        ) -> BoxFuture<'a, Result<T, RequestTransactionFailure>>,
    ) -> Result<T, BudgetError> {
        usage::request_transaction(
            &self.client,
            context,
            TRANSACTION_ATTEMPTS,
            RequestBudgetTransaction {
                backoff: crate::store::contention::backoff,
                start: start_transaction,
                commit: async |session: &mut ClientSession| {
                    platform_stop_commit_outcome(commit_transaction(session).await)
                },
                abort: async |session: &mut ClientSession| session.abort_guarded().await,
            },
            body,
        )
        .await
    }
}

// formal: core — Pass the real Agent and policy, same-session codecs and existing guarded liability writers to the Usage reservation. | cma_usage::budget_request_rules::request_parent_allowed
async fn reserve_in(
    store: &MongoSandboxStore,
    scope: &RequestScope,
    request: &ModelRequest,
    session: &mut ClientSession,
) -> Result<Option<RequestHold>, RequestTransactionFailure> {
    usage::reserve(
        RequestReserveCollections {
            rows: &store.model_budget,
            agents: &store.agents,
            settings: &store.budget_settings,
        },
        scope,
        request,
        session,
        RequestReservePorts {
            context: store,
            decode_agent: |row| read_agent(row).map_err(ApplyError::Domain),
            agent_evidence: |agent: &Agent| RequestAgentEvidence {
                id: &agent.id,
                owner: &agent.owner,
                status: agent.status,
                last_sequence: agent.conversation.last_seq,
            },
            decode_models: |row| {
                let settings: layer2_core::PlatformSettings =
                    mongodb::bson::deserialize_from_document(
                        row.get_document("settings")
                            .map_err(|_| domain(BudgetError::Unavailable))?
                            .clone(),
                    )
                    .map_err(|_| domain(BudgetError::Unavailable))?;
                Ok(settings.model_budget.request_models)
            },
            decode_parent: decode,
            snapshot: |store, owner, session| Box::pin(fenced_snapshot(store, owner, session)),
            unbudgeted: |store, snapshot, timestamp, session| {
                Box::pin(require_unbudgeted(
                    store,
                    snapshot,
                    timestamp,
                    AdmissionCause::Continuation,
                    session,
                ))
            },
            read_owner: |store, agent, policy, timestamp, session| {
                Box::pin(owner_budget(store, agent, policy, timestamp, session))
            },
            admit_liability: |store, snapshot, owner, liability, timestamp, session| {
                Box::pin(admit_liability(
                    store, snapshot, owner, liability, timestamp, session,
                ))
            },
            save: |store, key, row, session| {
                Box::pin(async move {
                    match row {
                        RequestBudgetRow::Owner(owner) => save(store, key, owner, session).await,
                        RequestBudgetRow::Turn(turn) => save(store, key, turn, session).await,
                        RequestBudgetRow::Hold(hold) => save(store, key, hold, session).await,
                    }
                })
            },
            now,
            codec: request_codec(),
            policy: |snapshot: &PolicySnapshot| snapshot.owner.as_ref(),
        },
    )
    .await
    .map_err(request_error)
}

// formal: core — Apply the retained settlement through the original codecs and same-session counter mirror. | cma_usage::budget_request_rules::request_settlement_plan
async fn settle_in(
    store: &MongoSandboxStore,
    hold: &RequestHold,
    usage_data: RequestUsage,
    session: &mut ClientSession,
) -> Result<(), RequestTransactionFailure> {
    usage::settle(
        &store.model_budget,
        hold,
        usage_data,
        session,
        RequestSettlementPorts {
            context: store,
            mirror: |store, start, shard, change, session| {
                Box::pin(super::counter_accounting::mirror(
                    store, start, shard, change, session,
                ))
            },
            save: |store, key, row, session| {
                Box::pin(async move {
                    match row {
                        RequestBudgetRow::Owner(owner) => save(store, key, owner, session).await,
                        RequestBudgetRow::Turn(turn) => save(store, key, turn, session).await,
                        RequestBudgetRow::Hold(hold) => save(store, key, hold, session).await,
                    }
                })
            },
            now,
            codec: request_codec(),
        },
    )
    .await
    .map_err(request_error)
}

#[async_trait::async_trait]
impl RequestBudget for MongoSandboxStore {
    // formal: core — Validate the original request ID before acquiring the platform write lock. | cma_usage::budget_request_rules::request_id_admitted
    async fn reserve_request(
        &self,
        scope: &RequestScope,
        request: &ModelRequest,
    ) -> Result<Option<RequestHold>, BudgetError> {
        if !request_id_admitted(scope.turn_sequence, scope.request_id.as_bytes()) {
            return Err(BudgetError::Unavailable);
        }
        let _platform = self.platform_write_guard().await;
        self.run_request_transaction(
            &(self, scope, request),
            |&(store, scope, request), session| {
                Box::pin(reserve_in(store, scope, request, session))
            },
        )
        .await
    }

    // formal: core — Keep the distinct settlement lock and confirmed transaction result. | cma_usage::budget_transition_rules::budget_transition_commit_result
    async fn settle_request(
        &self,
        hold: &RequestHold,
        usage_data: RequestUsage,
    ) -> Result<(), BudgetError> {
        let _platform = self.platform_settlement_guard().await;
        self.run_request_transaction(
            &(self, hold, usage_data),
            |&(store, hold, usage_data), session| {
                Box::pin(settle_in(store, hold, usage_data, session))
            },
        )
        .await
    }
}
