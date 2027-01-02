use mongodb::bson::doc;

use crate::budget_request_rules::{
    request_owner_prices_match, request_settlement_balances, request_settlement_plan,
    RequestHoldEvidence, RequestSettlementAmount, RequestSettlementBalances, RequestSettlementPlan,
};

use super::{
    ledger_key, request_key, BudgetCounterChange, BudgetError, ClientSession, Collection, Document,
    ModelRequest, RequestBudgetRow, RequestHold, RequestScope, RequestSettlementPorts,
    RequestUsage,
};

// formal: core — Use the retained hold and actual usage, then apply the checked balances in the original same-session write order. | budget_request_rules::request_settlement_plan
pub async fn settle<C: Sync, E>(
    rows: &Collection<Document>,
    hold: &RequestHold,
    usage: RequestUsage,
    session: &mut ClientSession,
    ports: RequestSettlementPorts<'_, C, E>,
) -> Result<(), E> {
    let budget_error = ports.codec.budget_error;
    let driver_error = ports.codec.driver_error;
    let unavailable = || budget_error(BudgetError::Unavailable);
    let key = request_key(&hold.scope);
    let raw = rows
        .find_one(doc! {"_id": &key})
        .session(&mut *session)
        .await
        .map_err(driver_error)?
        .ok_or_else(unavailable)?;
    let mut record = (ports.codec.decode_hold)(&raw)?;
    let [stored, supplied] = [&record.hold, hold].map(|value| {
        let RequestHold {
            scope:
                RequestScope {
                    agent_id,
                    turn_sequence,
                    request_id,
                },
            request:
                ModelRequest {
                    model,
                    input_bytes,
                    max_output_tokens,
                    fingerprint,
                },
            input_tokens_bound,
        } = value;
        RequestHoldEvidence {
            agent: agent_id.as_str(),
            turn: *turn_sequence,
            request_id,
            model,
            input_bytes: *input_bytes,
            max_output_tokens: *max_output_tokens,
            fingerprint,
            input_tokens_bound: *input_tokens_bound,
        }
    });
    match request_settlement_plan(
        stored,
        supplied,
        record
            .settled
            .map(|previous| (previous.input_tokens, previous.output_tokens)),
        (usage.input_tokens, usage.output_tokens),
    ) {
        RequestSettlementPlan::Apply => {}
        RequestSettlementPlan::Replay => return Ok(()),
        RequestSettlementPlan::Unavailable => return Err(unavailable()),
    }

    let actual = record
        .policy
        .value_usage(usage.input_tokens, usage.output_tokens)
        .map_err(budget_error)?;
    let owner_key = (ports.codec.owner_key)(&record.owner);
    let raw = rows
        .find_one(doc! {"_id": &owner_key})
        .session(&mut *session)
        .await
        .map_err(driver_error)?
        .ok_or_else(unavailable)?;
    let mut owner = (ports.codec.decode_owner)(&raw)?;
    owner
        .advance(
            &record.policy,
            (ports.now)(ports.context).map_err(budget_error)?,
        )
        .map_err(budget_error)?;
    if !request_owner_prices_match(
        owner.token_units,
        record.policy.input_token_units,
        record.policy.output_token_units,
    ) {
        return Err(unavailable());
    }

    let ledger_key = ledger_key(&hold.scope);
    let raw = rows
        .find_one(doc! {"_id": &ledger_key})
        .session(&mut *session)
        .await
        .map_err(driver_error)?
        .ok_or_else(unavailable)?;
    let mut ledger = (ports.codec.decode_turn)(&raw)?;
    let next = request_settlement_balances(
        RequestSettlementBalances {
            owner_reserved: owner.reserved,
            owner_spent: owner.spent,
            turn_reserved: ledger.reserved,
            turn_spent: ledger.spent,
            bound_violated: ledger.bound_violated,
        },
        RequestSettlementAmount {
            release: record.reserved,
            debit: actual,
            observed_input: usage.input_tokens,
            observed_output: usage.output_tokens,
            input_bound: hold.input_tokens_bound,
            output_bound: hold.request.max_output_tokens,
        },
    )
    .ok_or_else(unavailable)?;
    owner.reserved = next.owner_reserved;
    owner.spent = next.owner_spent;
    ledger.reserved = next.turn_reserved;
    ledger.spent = next.turn_spent;
    ledger.bound_violated = next.bound_violated;
    (ports.mirror)(
        ports.context,
        record.period_start,
        record.period_shard,
        BudgetCounterChange {
            retained: 0,
            released: record.reserved,
            debit: actual,
        },
        session,
    )
    .await?;

    record.settled = Some(usage);
    (ports.save)(
        ports.context,
        &owner_key,
        RequestBudgetRow::Owner(&owner),
        session,
    )
    .await?;
    (ports.save)(
        ports.context,
        &ledger_key,
        RequestBudgetRow::Turn(&ledger),
        session,
    )
    .await?;
    (ports.save)(
        ports.context,
        &key,
        RequestBudgetRow::Hold(&record),
        session,
    )
    .await
}
