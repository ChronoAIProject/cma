//! In-memory plans for the original bulk outbox retirement writes.

use std::collections::BTreeSet;

use bson::Document;
use cma_types::{CompensationDebtKind, OutboxStatus};

use crate::outbox_retire_plan_rules::{
    fresh_guard_transfer, mint_guard_transfer_route, pending_retirement_plan, retire_guard_insert,
    retirement_finished_batch, retirement_guard_lineage, retirement_guard_write_order,
    retirement_key_conflict, retirement_parent_scope, retirement_prefetched_guard,
    retirement_seal_selection, retirement_successor_write, retirement_target_route,
    FreshGuardTransfer, MintGuardTransferRoute, ObservedMintGuard, PendingRetirementPlan,
    RetireGuardInsert, RetirementMintTarget, RetirementOriginIdentity, RetirementParentScope,
    RetirementPlanLink, RetirementSuccessorWrite, RetirementTargetRoute,
};

pub enum DebtWriteOp {
    Insert(Document),
    UpdateMatchedOne { filter: Document, update: Document },
}

pub struct PlannedGuardTransfer<D> {
    pub debts: Vec<D>,
    pub ops: Vec<DebtWriteOp>,
    pub inserted_keys: BTreeSet<String>,
}

pub struct RetireDebtPlanContext<'a> {
    pub parent: Option<&'a Document>,
    pub guard_row: Option<&'a Document>,
    pub known_debt_ids: Option<&'a BTreeSet<String>>,
}

#[derive(Clone, Copy)]
pub enum FreshGuardResolution {
    Transferred,
    NeverReserved,
}

#[derive(Clone, Copy)]
pub enum RetirementPlanError {
    InvalidResource,
    Superseded,
    InvalidLineage,
    Duplicate,
    MissingSuccessfulMint,
}

pub trait RetirementDebtPlanPort {
    type Origin;
    type Guard;
    type GuardState;
    type Target: Clone;
    type Intent;
    type Debt;
    type Authority;
    type Error;

    fn validate_origin(&self, origin: &Self::Origin) -> Result<(), Self::Error>;
    fn identity<'a>(&self, origin: &'a Self::Origin) -> RetirementOriginIdentity<'a>;
    fn lease(&self, parent: &Document, origin: &Self::Origin) -> Result<(), Self::Error>;
    fn retirement_phase(&self, parent: &Document) -> Result<(), Self::Error>;
    fn guard_origin<'a>(&self, guard: &'a Self::Guard) -> &'a Self::Origin;
    fn guard_debt_key<'a>(&self, guard: &'a Self::Guard) -> &'a str;
    fn guard_mint_key<'a>(&self, guard: &'a Self::Guard) -> &'a str;
    fn write_fence(&self, origin: &Self::Origin) -> u64;
    fn link<'a>(&self, origin: &'a Self::Origin) -> RetirementPlanLink<'a>;
    fn guard_row(&self, guard: &Self::Guard, row: &Document) -> Result<(), Self::Error>;
    fn debt_reference(&self, origin: &Self::Origin) -> Self::Debt;
    fn reference_key<'a>(&self, debt: &'a Self::Debt) -> &'a str;
    fn original_mint(
        &self,
        row: &Document,
        guard: &Self::Guard,
    ) -> Result<Option<Self::Target>, Self::Error>;
    fn original_status(&self, row: &Document) -> Result<OutboxStatus, Self::Error>;
    fn original_state(&self, row: &Document) -> Result<Self::GuardState, Self::Error>;
    fn state<'a>(&self, state: &'a Self::GuardState) -> ObservedMintGuard<'a>;
    fn mint_target<'a>(&self, target: &'a Self::Target) -> Option<RetirementMintTarget<'a>>;
    fn preempted(&self, parent: &Document) -> Result<bool, Self::Error>;
    fn successor_link(
        &self,
        retirement: RetirementPlanLink<'_>,
        key: &str,
    ) -> Result<Document, Self::Error>;
    fn existing_successor<'a>(
        &self,
        row: &'a Document,
    ) -> Result<Option<&'a Document>, Self::Error>;
    fn set_successor(
        &self,
        guard: &Self::Guard,
        link: Document,
    ) -> Result<DebtWriteOp, Self::Error>;
    fn resolve_guard(
        &self,
        guard: &Self::Guard,
        row: &Document,
        retirement: RetirementPlanLink<'_>,
        key: &str,
        resolution: FreshGuardResolution,
    ) -> Result<DebtWriteOp, Self::Error>;
    fn authorize(
        &self,
        parent: &Document,
        origin: &Self::Origin,
        intent: &Self::Intent,
    ) -> Result<(), Self::Error>;
    fn kind(&self, intent: &Self::Intent) -> CompensationDebtKind;
    fn key(&self, origin: &Self::Origin, kind: CompensationDebtKind) -> String;
    fn credential_intent(&self, targets: Vec<Self::Target>) -> Self::Intent;
    fn pending_doc<F: FnOnce(Vec<Self::Target>) -> Self::Authority>(
        &self,
        origin: &Self::Origin,
        intent: &Self::Intent,
        source_guard: Option<&str>,
        now_ms: i64,
        seal: Option<F>,
    ) -> Result<Document, Self::Error>;
    fn refuse(&self, error: RetirementPlanError) -> Self::Error;
}

// formal: blocked — Observe the BSON parent ID for retirement_parent_scope and use the existing lease encoder. | outbox_retire_plan::retirement_plan_admits_only_the_recorded_guard_and_fence
fn validate_parent<P: RetirementDebtPlanPort>(
    port: &P,
    origin: &P::Origin,
    parent: &Document,
) -> Result<(), P::Error> {
    port.validate_origin(origin)?;
    match retirement_parent_scope(port.identity(origin), parent.get_str("_id").ok()) {
        RetirementParentScope::InvalidResource => {
            return Err(port.refuse(RetirementPlanError::InvalidResource));
        }
        RetirementParentScope::Superseded => {
            return Err(port.refuse(RetirementPlanError::Superseded));
        }
        RetirementParentScope::Current => (),
    }
    port.lease(parent, origin)
}

// formal: blocked — Build the immutable BSON writes in the original order using retirement_guard_lineage, mint_guard_transfer_route, fresh_guard_transfer, retirement_target_route, retirement_successor_write and retire_guard_insert. | outbox_retire_plan::retirement_plan_admits_only_the_recorded_guard_and_fence
#[allow(clippy::too_many_arguments)]
pub fn plan_mint_guard_transfer<
    P: RetirementDebtPlanPort,
    F: FnOnce(Vec<P::Target>) -> P::Authority,
>(
    port: &P,
    guard: &P::Guard,
    retire: &P::Origin,
    targets: &[P::Target],
    now_ms: i64,
    context: RetireDebtPlanContext<'_>,
    seal: Option<F>,
) -> Result<Option<PlannedGuardTransfer<P::Debt>>, P::Error> {
    let Some((parent, row, known)) =
        retirement_prefetched_guard(context.parent, context.guard_row, context.known_debt_ids)
    else {
        return Ok(None);
    };
    validate_parent(port, retire, parent)?;
    port.retirement_phase(parent)?;
    let source = port.guard_origin(guard);
    let link = port.link(retire);
    if !retirement_guard_lineage(
        port.identity(source),
        port.identity(retire),
        port.write_fence(source),
        link.fence,
        parent.get_bool("owner_slot_released").ok(),
    ) {
        return Err(port.refuse(RetirementPlanError::InvalidLineage));
    }
    port.guard_row(guard, row)?;
    let original = port.debt_reference(source);
    let successor = port.debt_reference(retire);
    let mint = port.original_mint(row, guard)?;
    let phase = port.original_status(row)?;
    let state = port.original_state(row)?;
    let mut extra = Vec::new();
    for target in targets {
        match retirement_target_route(
            port.guard_mint_key(guard),
            mint.as_ref().and_then(|mint| port.mint_target(mint)),
            port.mint_target(target),
        ) {
            RetirementTargetRoute::Preserve => extra.push(target.clone()),
            RetirementTargetRoute::AlreadyGuarded => (),
            RetirementTargetRoute::Conflict => {
                return Err(port.refuse(RetirementPlanError::Duplicate))
            }
        }
    }
    let mut link_write = None;
    let mut debts = vec![original];
    let mut source_guard = None;
    let mut resolve = None;
    let successor_key = port.reference_key(&successor);
    match mint_guard_transfer_route(phase, port.state(&state), mint.is_some(), link) {
        MintGuardTransferRoute::Fresh => {
            match fresh_guard_transfer(
                port.preempted(parent)?,
                mint.is_some(),
                port.write_fence(source),
                link.fence,
            ) {
                FreshGuardTransfer::FallBack => return Ok(None),
                FreshGuardTransfer::Superseded => {
                    return Err(port.refuse(RetirementPlanError::Superseded))
                }
                FreshGuardTransfer::Transfer => {
                    extra.push(
                        mint.ok_or_else(|| {
                            port.refuse(RetirementPlanError::MissingSuccessfulMint)
                        })?,
                    );
                    source_guard = Some(port.guard_debt_key(guard));
                    resolve = Some(FreshGuardResolution::Transferred);
                }
                FreshGuardTransfer::NeverReserved => {
                    resolve = Some(FreshGuardResolution::NeverReserved)
                }
            }
        }
        MintGuardTransferRoute::Preserve => (),
        MintGuardTransferRoute::WriteSuccessor => {
            extra
                .push(mint.ok_or_else(|| port.refuse(RetirementPlanError::MissingSuccessfulMint))?);
            source_guard = Some(port.guard_debt_key(guard));
            let expected = port.successor_link(link, successor_key)?;
            let existing = port.existing_successor(row)?;
            match retirement_successor_write(existing.map(|stored| stored == &expected)) {
                RetirementSuccessorWrite::Conflict => {
                    return Err(port.refuse(RetirementPlanError::Duplicate))
                }
                RetirementSuccessorWrite::Keep => (),
                RetirementSuccessorWrite::Write => {
                    link_write = Some(port.set_successor(guard, expected)?)
                }
            }
        }
        MintGuardTransferRoute::MissingSuccessfulMint => {
            return Err(port.refuse(RetirementPlanError::MissingSuccessfulMint));
        }
        MintGuardTransferRoute::FallBack => return Ok(None),
        MintGuardTransferRoute::Superseded => {
            return Err(port.refuse(RetirementPlanError::Superseded))
        }
    }
    let mut inserted_keys = BTreeSet::new();
    let insert = match retire_guard_insert(extra.len(), known.contains(successor_key)) {
        RetireGuardInsert::FallBack => return Ok(None),
        RetireGuardInsert::None => None,
        RetireGuardInsert::Insert => {
            let intent = port.credential_intent(extra);
            let doc = port.pending_doc(retire, &intent, source_guard, now_ms, seal)?;
            inserted_keys.insert(successor_key.to_owned());
            Some(DebtWriteOp::Insert(doc))
        }
    };
    let guard_write = resolve
        .map(|resolution| port.resolve_guard(guard, row, link, successor_key, resolution))
        .transpose()?;
    if insert.is_some() {
        debts.push(successor);
    }
    Ok(Some(PlannedGuardTransfer {
        debts,
        ops: retirement_guard_write_order(link_write, insert, guard_write),
        inserted_keys,
    }))
}

// formal: blocked — Run existing BSON encoders in input order and use pending_retirement_plan, retirement_key_conflict and retirement_seal_selection to select the batch. | outbox_retire_plan::retirement_plan_admits_only_the_recorded_guard_and_fence
pub fn plan_pending_retirement<
    P: RetirementDebtPlanPort,
    F: FnOnce(Vec<P::Target>) -> P::Authority,
>(
    port: &P,
    origin: &P::Origin,
    intents: &[P::Intent],
    now_ms: i64,
    context: RetireDebtPlanContext<'_>,
    already_planned: &BTreeSet<String>,
    mut seal: Option<F>,
) -> Result<Option<Vec<DebtWriteOp>>, P::Error> {
    match pending_retirement_plan(
        intents.len(),
        seal.is_some(),
        context.parent.is_some(),
        context.known_debt_ids.is_some(),
    ) {
        PendingRetirementPlan::Empty => return Ok(Some(Vec::new())),
        PendingRetirementPlan::FallBack => return Ok(None),
        PendingRetirementPlan::Validate => (),
    }
    let (Some(parent), Some(known)) = (context.parent, context.known_debt_ids) else {
        return Ok(None);
    };
    validate_parent(port, origin, parent)?;
    let mut seen = already_planned.clone();
    for intent in intents {
        port.authorize(parent, origin, intent)?;
        let key = port.key(origin, port.kind(intent));
        if retirement_key_conflict(known.contains(&key), seen.contains(&key)) {
            return Ok(None);
        }
        seen.insert(key);
    }
    let mut ops = Vec::with_capacity(intents.len());
    for intent in intents {
        let (selected, remaining) = retirement_seal_selection(port.kind(intent), seal);
        seal = remaining;
        let document = port.pending_doc(origin, intent, None, now_ms, selected)?;
        ops.push(DebtWriteOp::Insert(document));
    }
    Ok(retirement_finished_batch(seal.is_some(), ops))
}
