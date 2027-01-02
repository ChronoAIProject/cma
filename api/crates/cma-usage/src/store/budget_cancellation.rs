//! Release an unexecuted command's retained liability in its original transaction.

use cma_conversation_types::sandbox::agent_io::AgentResponseStatus;
use cma_types::AgentId;
use mongodb::{
    bson::{doc, Document},
    error::Error as MongoError,
    ClientSession, Collection,
};

use crate::budget::{BudgetError, OwnerBudget};
use crate::budget_cancellation_rules::{
    budget_cancellation_admitted, budget_cancellation_balance, budget_cancellation_plan,
    BudgetCancellationPlan, BudgetCancellationReservation,
};
use crate::budget_counter_rules::BudgetCounterChange;
use crate::budget_parent::TurnRecord;

pub struct BudgetCancellationCommand<'a, D> {
    pub status: AgentResponseStatus,
    pub dispatch: Option<&'a D>,
    pub command_id: &'a str,
    pub agent: &'a AgentId,
}

pub struct BudgetCancellationPorts<E, Mirror, SaveOwner, SaveTurn> {
    pub command_key: fn(&str) -> String,
    pub decode_owner: fn(&Document) -> Result<OwnerBudget, E>,
    pub decode_turn: fn(&Document) -> Result<TurnRecord, E>,
    pub mirror: Mirror,
    pub save_owner: SaveOwner,
    pub save_turn: SaveTurn,
    pub budget_error: fn(BudgetError) -> E,
    pub driver_error: fn(MongoError) -> E,
}

// formal: core — Check the original reservation and route its admitted liability through the actual same-session platform and owner writes. | budget_cancellation_rules::budget_cancellation_plan
pub async fn release_unexecuted<D, E>(
    rows: &Collection<Document>,
    command: BudgetCancellationCommand<'_, D>,
    session: &mut ClientSession,
    ports: BudgetCancellationPorts<
        E,
        impl AsyncFnOnce(
            Option<u64>,
            Option<u16>,
            BudgetCounterChange,
            &mut ClientSession,
        ) -> Result<(), E>,
        impl AsyncFnOnce(&str, &OwnerBudget, &mut ClientSession) -> Result<(), E>,
        impl AsyncFnOnce(&str, &TurnRecord, &mut ClientSession) -> Result<(), E>,
    >,
) -> Result<(), E> {
    if !budget_cancellation_admitted(command.status, command.dispatch) {
        return Ok(());
    }
    let key = (ports.command_key)(command.command_id);
    let Some(document) = rows
        .find_one(doc! {"_id": &key})
        .session(&mut *session)
        .await
        .map_err(ports.driver_error)?
    else {
        return Ok(());
    };
    let mut record = (ports.decode_turn)(&document)?;
    let (units, period_start, period_shard) = match budget_cancellation_plan(
        BudgetCancellationReservation {
            settled: record.reservation.settled,
            sequence: record.turn_sequence,
            agent: record.agent_id.as_str(),
            units: record.reservation.reserved_units,
            period_start: record.period_start,
            period_shard: record.period_shard,
        },
        command.agent.as_str(),
    ) {
        BudgetCancellationPlan::Skip => return Ok(()),
        BudgetCancellationPlan::Unavailable => {
            return Err((ports.budget_error)(BudgetError::Unavailable));
        }
        BudgetCancellationPlan::Release {
            units,
            period_start,
            period_shard,
        } => (units, period_start, period_shard),
    };
    let owner_key = format!("owner:{}", record.owner.as_str());
    let mut owner = rows
        .find_one(doc! {"_id": &owner_key})
        .session(&mut *session)
        .await
        .map_err(ports.driver_error)?
        .as_ref()
        .map(ports.decode_owner)
        .transpose()?
        .ok_or_else(|| (ports.budget_error)(BudgetError::Unavailable))?;
    owner.reserved = budget_cancellation_balance(owner.reserved, units)
        .ok_or_else(|| (ports.budget_error)(BudgetError::Unavailable))?;
    (ports.mirror)(
        period_start,
        period_shard,
        BudgetCounterChange {
            released: units,
            ..Default::default()
        },
        session,
    )
    .await?;
    record.reservation.settled = true;
    (ports.save_owner)(&owner_key, &owner, session).await?;
    (ports.save_turn)(&key, &record, session).await
}
