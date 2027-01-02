//! A confirmed request transaction permits one upstream send.

use cma_sandbox_domain::status::AgentStatus;
use cma_types::{AgentId, SubjectId};
use futures_util::future::BoxFuture;
use mongodb::{bson::Document, error::Error as MongoError, Client, ClientSession, Collection};
use serde::{Deserialize, Serialize};

use crate::budget::{
    BudgetError, BudgetPolicy, ModelRequest, OwnerBudget, RequestHold, RequestScope, RequestUsage,
};
use crate::budget_counter_accounting::Charge;
use crate::budget_counter_rules::BudgetCounterChange;
use crate::budget_parent::TurnRecord;
use crate::budget_request_rules::{request_budget_key, RequestKeyKind};
use crate::budget_transition_rules::{budget_transition_commit_result, BudgetTransitionCommit};

mod admission;
mod settlement;

pub use self::admission::reserve;
pub use self::settlement::settle;
pub use crate::budget_stop_authority::PlatformStopTransaction as RequestBudgetTransaction;

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequestRecord {
    hold: RequestHold,
    owner: SubjectId,
    policy: BudgetPolicy,
    reserved: u64,
    settled: Option<RequestUsage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    period_start: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    period_shard: Option<u16>,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequestTurnLedger {
    spent: u64,
    reserved: u64,
    calls: u64,
    bound_violated: bool,
}

pub enum RequestBudgetRow<'a> {
    Owner(&'a OwnerBudget),
    Turn(&'a RequestTurnLedger),
    Hold(&'a RequestRecord),
}

pub struct RequestBudgetCodec<E> {
    pub decode_hold: fn(&Document) -> Result<RequestRecord, E>,
    pub decode_turn: fn(&Document) -> Result<RequestTurnLedger, E>,
    pub decode_owner: fn(&Document) -> Result<OwnerBudget, E>,
    pub owner_key: fn(&SubjectId) -> String,
    pub budget_error: fn(BudgetError) -> E,
    pub driver_error: fn(MongoError) -> E,
}

pub struct RequestReserveCollections<'a> {
    pub rows: &'a Collection<Document>,
    pub agents: &'a Collection<Document>,
    pub settings: &'a Collection<Document>,
}

pub struct RequestAgentEvidence<'a> {
    pub id: &'a AgentId,
    pub owner: &'a SubjectId,
    pub status: AgentStatus,
    pub last_sequence: u64,
}

pub struct RequestReservePorts<'context, C, A, S, E> {
    pub context: &'context C,
    pub decode_agent: fn(&Document) -> Result<A, E>,
    pub agent_evidence: for<'a> fn(&'a A) -> RequestAgentEvidence<'a>,
    pub decode_models: fn(&Document) -> Result<Vec<crate::budget::RequestModelPolicy>, E>,
    pub decode_parent: fn(&Document) -> Result<TurnRecord, E>,
    pub snapshot:
        for<'a> fn(&'a C, &'a SubjectId, &'a mut ClientSession) -> BoxFuture<'a, Result<S, E>>,
    pub unbudgeted:
        for<'a> fn(&'a C, &'a S, u64, &'a mut ClientSession) -> BoxFuture<'a, Result<(), E>>,
    pub read_owner: for<'a> fn(
        &'a C,
        &'a A,
        &'a BudgetPolicy,
        u64,
        &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<OwnerBudget, E>>,
    pub admit_liability: for<'a> fn(
        &'a C,
        &'a S,
        &'a SubjectId,
        u64,
        u64,
        &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<Option<Charge>, E>>,
    pub save: for<'a> fn(
        &'a C,
        &'a str,
        RequestBudgetRow<'a>,
        &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<(), E>>,
    pub now: fn(&C) -> Result<u64, BudgetError>,
    pub codec: RequestBudgetCodec<E>,
    pub policy: fn(&S) -> Option<&BudgetPolicy>,
}

pub struct RequestSettlementPorts<'context, C, E> {
    pub context: &'context C,
    pub mirror: for<'a> fn(
        &'a C,
        Option<u64>,
        Option<u16>,
        BudgetCounterChange,
        &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<(), E>>,
    pub save: for<'a> fn(
        &'a C,
        &'a str,
        RequestBudgetRow<'a>,
        &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<(), E>>,
    pub now: fn(&C) -> Result<u64, BudgetError>,
    pub codec: RequestBudgetCodec<E>,
}

// formal: core — Use the original request identity with the proved hold namespace. | budget_request_rules::request_budget_key
fn request_key(scope: &RequestScope) -> String {
    request_budget_key(
        RequestKeyKind::Hold,
        scope.agent_id.as_str(),
        &scope.request_id,
    )
}

// formal: core — Write the original turn in decimal in the proved request-turn namespace. | budget_request_rules::request_budget_key
fn ledger_key(scope: &RequestScope) -> String {
    request_budget_key(
        RequestKeyKind::Turn,
        scope.agent_id.as_str(),
        &scope.turn_sequence.to_string(),
    )
}

pub enum RequestTransactionFailure {
    Retry,
    Refused(BudgetError),
}

// formal: core — Return the staged body result only after the original guarded commit is confirmed. | budget_transition_rules::budget_transition_commit_result
pub async fn request_transaction<C, T>(
    client: &Client,
    context: &C,
    attempts: usize,
    mut transaction: RequestBudgetTransaction<
        impl AsyncFnMut(usize),
        impl AsyncFnMut(&mut ClientSession) -> Result<(), MongoError>,
        impl AsyncFnMut(&mut ClientSession) -> BudgetTransitionCommit,
        impl AsyncFnMut(&mut ClientSession) -> Result<(), MongoError>,
    >,
    mut body: impl for<'a> FnMut(
        &'a C,
        &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<T, RequestTransactionFailure>>,
) -> Result<T, BudgetError> {
    for attempt in 0..attempts {
        (transaction.backoff)(attempt).await;
        let mut session = client
            .start_session()
            .await
            .map_err(|_| BudgetError::Unavailable)?;
        (transaction.start)(&mut session)
            .await
            .map_err(|_| BudgetError::Unavailable)?;
        let staged = match body(context, &mut session).await {
            Ok(staged) => staged,
            Err(error) => {
                let _ = (transaction.abort)(&mut session).await;
                match error {
                    RequestTransactionFailure::Retry => continue,
                    RequestTransactionFailure::Refused(error) => return Err(error),
                }
            }
        };
        match budget_transition_commit_result((transaction.commit)(&mut session).await) {
            Some(true) => return Ok(staged),
            Some(false) => continue,
            None => return Err(BudgetError::Unavailable),
        }
    }
    Err(BudgetError::Unavailable)
}
