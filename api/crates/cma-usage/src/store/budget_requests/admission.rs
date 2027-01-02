use mongodb::bson::doc;

use crate::budget_request_rules::{
    request_call_plan, request_hold_available, request_input_bound, request_model_index,
    request_owner_plan, request_parent_allowed, request_source_allowed, request_spend_plan,
    RequestBudgetPlan, RequestOwnerPlan, RequestParentAuthority, RequestParentEvidence,
    RequestSpendEvidence,
};

use super::{
    ledger_key, request_key, BudgetError, ClientSession, ModelRequest, RequestBudgetRow,
    RequestHold, RequestRecord, RequestReserveCollections, RequestReservePorts, RequestScope,
};

// formal: core — Apply the live retained parent, spend and call evidence before the original platform and same-session writes. | budget_request_rules::request_spend_plan
pub async fn reserve<C: Sync, A, S, E>(
    collections: RequestReserveCollections<'_>,
    scope: &RequestScope,
    request: &ModelRequest,
    session: &mut ClientSession,
    ports: RequestReservePorts<'_, C, A, S, E>,
) -> Result<Option<RequestHold>, E> {
    let budget_error = ports.codec.budget_error;
    let driver_error = ports.codec.driver_error;
    let unavailable = || budget_error(BudgetError::Unavailable);
    let key = request_key(scope);
    let retained = collections
        .rows
        .find_one(doc! {"_id": &key})
        .session(&mut *session)
        .await
        .map_err(driver_error)?;
    if !request_hold_available(retained.as_ref()) {
        return Err(unavailable());
    }

    let document = collections
        .agents
        .find_one(doc! {"_id": scope.agent_id.as_str()})
        .session(&mut *session)
        .await
        .map_err(driver_error)?
        .ok_or_else(unavailable)?;
    let agent = (ports.decode_agent)(&document)?;
    let evidence = (ports.agent_evidence)(&agent);
    if !request_source_allowed(evidence.status, scope.turn_sequence, evidence.last_sequence) {
        return Err(unavailable());
    }

    let snapshot = (ports.snapshot)(ports.context, evidence.owner, session).await?;
    let policy = match request_owner_plan((ports.policy)(&snapshot).cloned()) {
        RequestOwnerPlan::Budgeted(policy) => policy,
        RequestOwnerPlan::Unbudgeted => {
            let timestamp = (ports.now)(ports.context).map_err(budget_error)?;
            (ports.unbudgeted)(ports.context, &snapshot, timestamp, session).await?;
            return Ok(None);
        }
    };
    let settings = collections
        .settings
        .find_one(doc! {"_id": "platform"})
        .session(&mut *session)
        .await
        .map_err(driver_error)?
        .ok_or_else(unavailable)?;
    let models = (ports.decode_models)(&settings)?;
    let model = request_model_index(&models, &request.model)
        .map(|index| &models[index])
        .ok_or_else(unavailable)?;
    let liability = model.quote(&policy, request).map_err(budget_error)?;

    let parent = collections
        .rows
        .find_one(doc! {
            "_id": crate::budget_parent::turn_key(evidence.id, scope.turn_sequence),
        })
        .session(&mut *session)
        .await
        .map_err(driver_error)?
        .ok_or_else(unavailable)?;
    let parent = (ports.decode_parent)(&parent)?;
    let reservation = &parent.reservation;
    if !request_parent_allowed(
        RequestParentEvidence {
            agent: parent.agent_id.as_str(),
            owner: parent.owner.as_str(),
            turn: parent.turn_sequence,
            settled: reservation.settled,
            input_units: reservation.policy.input_token_units,
            output_units: reservation.policy.output_token_units,
            timezone: &reservation.policy.day_timezone,
        },
        RequestParentAuthority {
            agent: evidence.id.as_str(),
            owner: evidence.owner.as_str(),
            turn: scope.turn_sequence,
            input_units: policy.input_token_units,
            output_units: policy.output_token_units,
            timezone: &policy.day_timezone,
        },
    ) {
        return Err(unavailable());
    }

    let ledger_key = ledger_key(scope);
    let mut ledger = collections
        .rows
        .find_one(doc! {"_id": &ledger_key})
        .session(&mut *session)
        .await
        .map_err(driver_error)?
        .as_ref()
        .map(ports.codec.decode_turn)
        .transpose()?
        .unwrap_or_default();
    let next_reserved = match request_spend_plan(RequestSpendEvidence {
        bound_violated: ledger.bound_violated,
        final_usage_known: reservation.final_usage_known,
        parent_observed: reservation.observed,
        parent_reserved: reservation.reserved_units,
        spent: ledger.spent,
        reserved: ledger.reserved,
        current_limit: policy.turn_limit,
        parent_limit: reservation.policy.turn_limit,
        liability,
    }) {
        RequestBudgetPlan::Allow(reserved) => reserved,
        RequestBudgetPlan::Unavailable => return Err(unavailable()),
        RequestBudgetPlan::Exhausted => return Err(budget_error(BudgetError::TurnExhausted)),
    };
    let next_calls = match request_call_plan(
        reservation.final_model_calls,
        ledger.calls,
        policy.max_calls_per_turn,
        reservation.policy.max_calls_per_turn,
    ) {
        RequestBudgetPlan::Allow(calls) => calls,
        RequestBudgetPlan::Unavailable => return Err(unavailable()),
        RequestBudgetPlan::Exhausted => return Err(budget_error(BudgetError::TurnExhausted)),
    };
    let timestamp = (ports.now)(ports.context).map_err(budget_error)?;
    let mut owner = (ports.read_owner)(ports.context, &agent, &policy, timestamp, session).await?;
    owner
        .reserve_liability(&policy, liability, timestamp)
        .map_err(budget_error)?;
    let charge = (ports.admit_liability)(
        ports.context,
        &snapshot,
        evidence.owner,
        liability,
        timestamp,
        session,
    )
    .await?;
    ledger.reserved = next_reserved;
    ledger.calls = next_calls;
    // The admitted quote has already checked this same addition.
    let input_tokens_bound = request_input_bound(request.input_bytes, model.input_overhead_tokens)
        .ok_or_else(unavailable)?;
    let hold = RequestHold {
        scope: scope.clone(),
        request: request.clone(),
        input_tokens_bound,
    };
    let record = RequestRecord {
        hold: hold.clone(),
        owner: evidence.owner.clone(),
        policy,
        reserved: liability,
        settled: None,
        period_start: charge.map(|charge| charge.start),
        period_shard: charge.and_then(|charge| charge.shard),
    };
    let owner_key = (ports.codec.owner_key)(evidence.owner);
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
    .await?;
    Ok(Some(hold))
}
