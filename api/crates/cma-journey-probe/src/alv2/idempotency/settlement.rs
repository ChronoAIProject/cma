use super::*;

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields, bound(deserialize = "'de: 'a"))]
pub(crate) struct RuntimeRecovery<'a> {
    pub original: Witness<'a, RuntimeEffect<'a>>,
    pub uncertainty: Witness<'a, RuntimeUncertainty<'a>>,
    pub recovered: Witness<'a, RuntimeEffect<'a>>,
    pub completion: Counter<'a>,
    pub checkpoint: Interval<'a>,
    pub ledger: Witness<'a, RuntimeLedger<'a>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(deny_unknown_fields, bound(deserialize = "'de: 'a"))]
pub(crate) struct RuntimeEffect<'a> {
    pub effect: &'a str,
    pub operation: &'a str,
    pub receipt_sha256: &'a str,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields, bound(deserialize = "'de: 'a"))]
pub(crate) struct RuntimeUncertainty<'a> {
    pub effect: RuntimeEffect<'a>,
    pub completion_before_lost_reply: EvidenceRef<'a>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields, bound(deserialize = "'de: 'a"))]
pub(crate) struct RuntimeLedger<'a> {
    pub original_effects: Vec<&'a str>,
    pub receipts: Vec<&'a str>,
    pub duplicate_setup_count: u64,
    pub duplicate_session_count: u64,
    pub orphan_processes: Vec<&'a str>,
    pub dirty_directories: Vec<&'a str>,
    pub retention_limit: usize,
}

impl RuntimeRecovery<'_> {
    pub(super) fn evaluate(&self, scope: &str, case: Case) -> Verdict<Value> {
        let original = self.original.require(scope, Source::Runtime)?;
        let uncertain = self.uncertainty.require(scope, Source::Operator)?;
        let recovered = self.recovered.require(scope, Source::Runtime)?;
        independent(self.original.evidence, self.uncertainty.evidence)?;
        check(
            id(original.effect)
                && id(original.operation)
                && digest(original.receipt_sha256)
                && original == &uncertain.effect
                && original == recovered,
            "runtime_effect_or_receipt_identity",
        )?;
        self.completion.witness.require(scope, Source::Runtime)?;
        check(
            uncertain.completion_before_lost_reply == self.completion.witness,
            "runtime_completed_before_uncertainty",
        )?;
        check(
            self.completion.clock_id == self.checkpoint.start.clock_id
                && self.completion.ticks_ns < self.checkpoint.start.ticks_ns,
            "runtime_completed_before_checkpoint_reentry",
        )?;
        let elapsed = self.checkpoint.elapsed(scope, Source::Runtime)?;
        check(elapsed <= 15_000_000, "checkpoint_latency")?;
        let ledger = self.ledger.require(scope, Source::Runtime)?;
        let retained = ledger
            .receipts
            .iter()
            .filter(|value| **value == original.receipt_sha256)
            .count();
        let unique = ledger.receipts.iter().copied().collect::<BTreeSet<_>>();
        check(
            ledger.retention_limit == 256
                && ledger.receipts.len() <= ledger.retention_limit
                && ledger.receipts.len() == unique.len()
                && unique.into_iter().all(digest)
                && ledger.original_effects == [original.effect]
                && retained == 1
                && ledger.duplicate_setup_count == 0
                && ledger.duplicate_session_count == 0
                && ledger.orphan_processes.is_empty()
                && ledger.dirty_directories.is_empty(),
            "runtime_receipt_retention_or_extra_effect",
        )?;
        check(
            matches!(case, Case::RepositoryReceipt | Case::SessionReceipt),
            "runtime_case",
        )?;
        Ok(json!({
            "original_effect_ref": original.effect,
            "recovered_effect_ref": recovered.effect,
            "terminal_receipt_sha256": original.receipt_sha256,
            "recovered_receipt_sha256": recovered.receipt_sha256,
            "duplicate_setup_count": ledger.duplicate_setup_count,
            "duplicate_session_count": ledger.duplicate_session_count,
            "orphan_process_count": ledger.orphan_processes.len(),
            "dirty_directory_count": ledger.dirty_directories.len(),
            "runtime_completed_before_uncertainty": true,
            "checkpoint_receipt_reused": true,
            "retained_terminal_receipt_count": retained,
        }))
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields, bound(deserialize = "'de: 'a"))]
pub(crate) struct SettlementAttempt<'a> {
    pub attempt: &'a str,
    pub operation: &'a str,
    pub obligation: &'a str,
    pub receipt: &'a str,
    pub applied: bool,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields, bound(deserialize = "'de: 'a"))]
pub(crate) struct LocalRelease<'a> {
    pub operation: &'a str,
    pub obligation: &'a str,
    pub receipt: &'a str,
    pub release_transaction: &'a str,
    pub terminal_or_accept_transaction: &'a str,
    pub slots: Vec<i64>,
    pub admitted_slots: i64,
    pub observations: Vec<SettlementAttempt<'a>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum RetirementDisposition {
    Revoked,
    NoIssuance,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields, bound(deserialize = "'de: 'a"))]
pub(crate) struct CredentialSettlement<'a> {
    pub operation: &'a str,
    pub original_issuance: &'a str,
    pub receipt_issuance: &'a str,
    pub receipt: &'a str,
    pub disposition: RetirementDisposition,
    pub active_keys_before: Vec<&'a str>,
    pub active_keys_settled: Vec<&'a str>,
    pub extra_charge_or_reservation_count: u64,
    pub observations: Vec<SettlementAttempt<'a>>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields, bound(deserialize = "'de: 'a"))]
pub(crate) struct DelayedIssuance<'a> {
    pub configured_delay_ns: u64,
    pub observation: Interval<'a>,
    pub attempted_issuance: &'a str,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields, bound(deserialize = "'de: 'a"))]
pub(crate) struct Compensation<'a> {
    pub local: Witness<'a, LocalRelease<'a>>,
    pub credential: Witness<'a, CredentialSettlement<'a>>,
    pub delayed: Option<DelayedIssuance<'a>>,
}

impl Compensation<'_> {
    pub(super) fn evaluate(&self, scope: &str, case: Case) -> Verdict<Value> {
        let local = self.local.require(scope, Source::Mongo)?;
        let credential = self.credential.require(scope, Source::NyxId)?;
        independent(self.local.evidence, self.credential.evidence)?;
        check(
            local.operation == credential.operation,
            "settlement_operation",
        )?;

        let ([first, .., settled], true) = (local.slots.as_slice(), local.slots.len() >= 3) else {
            return Err(Issue::Missing("slot_census"));
        };
        let delta = settled
            .checked_sub(*first)
            .ok_or(Issue::Contradiction("local_slot_delta"))?;
        let negative = local.slots.iter().filter(|count| **count < 0).count();
        check(
            delta == 0
                && negative == 0
                && first.checked_add(1) == Some(local.admitted_slots)
                && local.slots[1..local.slots.len() - 1].contains(&local.admitted_slots),
            "slot_census_or_negative_balance",
        )?;
        check(
            id(local.release_transaction)
                && local.release_transaction == local.terminal_or_accept_transaction,
            "same_transaction_slot_release",
        )?;
        let release_count = check_attempts(
            &local.observations,
            local.operation,
            local.obligation,
            local.receipt,
        )?;
        check(
            id(credential.original_issuance)
                && credential.receipt_issuance == credential.original_issuance,
            "original_issuance_receipt",
        )?;
        let credential_count = check_attempts(
            &credential.observations,
            credential.operation,
            credential.original_issuance,
            credential.receipt,
        )?;
        let before = keys(&credential.active_keys_before)?;
        let after = keys(&credential.active_keys_settled)?;
        let leaked = after.difference(&before).count();
        check(
            before == after && leaked == 0 && credential.extra_charge_or_reservation_count == 0,
            "credential_inventory_or_extra_charge",
        )?;

        let delayed = match (&self.delayed, case) {
            (None, Case::DelayedCredentialRetirement) => {
                return Err(Issue::Missing("delayed_issuance"))
            }
            (Some(delayed), Case::DelayedCredentialRetirement) => {
                check(
                    delayed.configured_delay_ns == 3_000_000_000
                        && delayed.observation.elapsed(scope, Source::Operator)?
                            >= delayed.configured_delay_ns
                        && delayed.attempted_issuance == credential.original_issuance
                        && credential.disposition == RetirementDisposition::NoIssuance,
                    "delayed_issuance_tombstone",
                )?;
                true
            }
            (None, _) => false,
            (Some(_), _) => return Err(Issue::Contradiction("case_variant")),
        };
        Ok(json!({
            "local_release_attempts": local.observations.len(),
            "local_release_effect_count": release_count,
            "local_slot_delta": delta,
            "negative_slot_observations": negative,
            "same_transaction_slot_release": true,
            "credential_retirement_attempts": credential.observations.len(),
            "credential_retirement_effect_count": credential_count,
            "credential_retirement_disposition": match credential.disposition {
                RetirementDisposition::Revoked => "Revoked",
                RetirementDisposition::NoIssuance => "NoIssuance",
            },
            "late_issuance_witnessed": delayed,
            "active_key_delta": 0,
            "leaked_active_keys": leaked,
        }))
    }
}

fn check_attempts(
    observations: &[SettlementAttempt<'_>],
    operation: &str,
    obligation: &str,
    receipt: &str,
) -> Verdict<usize> {
    if observations.len() < 10 {
        return Err(Issue::Missing("settlement_attempts"));
    }
    check(
        id(operation) && id(obligation) && id(receipt),
        "settlement_identity",
    )?;
    let mut attempts = BTreeSet::new();
    for item in observations {
        check(
            id(item.attempt)
                && attempts.insert(item.attempt)
                && item.operation == operation
                && item.obligation == obligation
                && item.receipt == receipt,
            "settlement_replay_identity",
        )?;
    }
    let applied = observations.iter().filter(|item| item.applied).count();
    check(applied == 1, "single_settlement_effect")?;
    Ok(applied)
}

fn keys<'a>(values: &[&'a str]) -> Verdict<BTreeSet<&'a str>> {
    let unique = values.iter().copied().collect::<BTreeSet<_>>();
    check(
        unique.len() == values.len() && unique.iter().copied().all(id),
        "key_inventory",
    )?;
    Ok(unique)
}
