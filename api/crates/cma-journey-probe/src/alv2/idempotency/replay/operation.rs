//! Per-operation replay evaluation against the authenticated receipt history.
use super::*;

impl OperationReplay<'_> {
    pub(super) fn evaluate(
        &self,
        scope: &str,
        expected: &ReplayExpectation<'_>,
        kind: &str,
    ) -> Verdict<Value> {
        self.reconciliation.check(scope)?;
        let original = self.original.require(scope, Source::Mongo)?;
        let identity_source = match original.request {
            OperationIdentity::Public {
                key,
                request_sha256,
            } => {
                check(
                    id(key) && digest(request_sha256) && expected.suffix != "pause_idle",
                    "public_operation_identity",
                )?;
                Source::PublicReceipt
            }
            OperationIdentity::Internal {
                durable_operation,
                input_sha256,
            } => {
                check(
                    durable_operation == original.operation && digest(input_sha256),
                    "internal_operation_identity",
                )?;
                Source::Mongo
            }
        };
        check(
            original.kind == kind
                && id(original.operation)
                && id(original.receipt)
                && expected.durable_deadline == original.deadline_ns.is_some()
                && original.deadline_ns != Some(0),
            "original_admission",
        )?;
        if self.retries.is_empty() {
            return Err(Issue::Missing("operation_replay_admissions"));
        }
        for retry in &self.retries {
            check(
                retry.require(scope, identity_source)? == original,
                "admission_identity_or_deadline",
            )?;
        }
        let terminal = self.settled.require(scope, Source::Mongo)?;
        check(
            terminal.valid()
                && terminal.state == expected.terminal_state
                && self.successor.is_some() == expected.superseded
                && terminal.operation == self.successor.unwrap_or(original.operation)
                && (self.successor.is_some() || terminal.receipt == original.receipt),
            "operation_terminal_identity",
        )?;
        if identity_source == Source::PublicReceipt {
            verify_terminal_reads(scope, terminal, &self.terminal_replays)?;
        } else {
            if self.terminal_replays.is_empty() {
                return Err(Issue::Missing("operation_replay_terminal_reads"));
            }
            for replay in &self.terminal_replays {
                check(
                    replay.require(scope, Source::Mongo)? == terminal,
                    "terminal_receipt_identical",
                )?;
            }
        }
        if expected.needs_stale_authority && self.stale_authority.is_none() {
            return Err(Issue::Missing("operation_stale_authority"));
        }
        if let Some(stale) = &self.stale_authority {
            check(
                stale.current.operation == terminal.operation
                    && stale.settled.value == *terminal
                    && (!expected.superseded || stale.original.operation == original.operation),
                "operation_stale_authority_lineage",
            )?;
            stale.verify(scope, terminal.state)?;
        }
        let regressions =
            receipt_regressions(scope, original, terminal, self.successor, &self.history)?;
        check(regressions == 0, "receipt_state_regressions")?;
        let effects = if offline_deletion(expected.suffix) {
            let effects = self.effects.require(scope, Source::Mongo)?;
            check(
                (
                    self.settled.evidence.artifact,
                    self.settled.evidence.locator,
                ) != (
                    self.effects.evidence.artifact,
                    self.effects.evidence.locator,
                ),
                "independent_tombstone_evidence",
            )?;
            effects
        } else {
            let effects = self.effects.require(scope, Source::Runtime)?;
            independent(self.settled.evidence, self.effects.evidence)?;
            effects
        };
        let distinct = effects.effect_ids.iter().copied().collect::<BTreeSet<_>>();
        check(
            effects.operation == terminal.operation
                && distinct.len() == expected.effect_count
                && distinct.len() == effects.effect_ids.len()
                && distinct.into_iter().all(id)
                && !effects.unauthorized_state_changed,
            "independent_replay_effects",
        )?;
        Ok(json!({
            "same_logical_identity": true,
            "original_deadline_preserved": true,
            "terminal_receipt_identical": true,
            "duplicate_effect_count": 0,
            "receipt_state_regressions": regressions,
            "unauthorized_state_mutation_count": 0,
        }))
    }
}

pub(super) fn receipt_regressions(
    scope: &str,
    original: &Admission<'_>,
    terminal: &TerminalReceipt<'_>,
    successor: Option<&str>,
    history: &[Witness<'_, ReceiptTransition<'_>>],
) -> Verdict<usize> {
    let [first, _, ..] = history else {
        return Err(Issue::Missing("ordered_receipt_history"));
    };
    let start = first.require(scope, Source::Mongo)?;
    check(
        start.phase == ReceiptPhase::Admitted
            && start.operation == original.operation
            && start.receipt == original.receipt
            && start.position > 0,
        "receipt_history_start",
    )?;
    let mut seen = BTreeSet::from([(first.evidence.artifact, first.evidence.locator)]);
    let mut previous = start;
    let mut regressions = 0;
    let mut crossed_successor = false;
    for witness in &history[1..] {
        let next = witness.require(scope, Source::Mongo)?;
        check(
            previous.position.checked_add(1) == Some(next.position)
                && seen.insert((witness.evidence.artifact, witness.evidence.locator)),
            "receipt_history_order",
        )?;
        let transition_valid = if previous.operation == next.operation {
            next.receipt == previous.receipt
                && match (previous.phase, next.phase) {
                    (
                        ReceiptPhase::Admitted,
                        ReceiptPhase::Admitted
                        | ReceiptPhase::Executing
                        | ReceiptPhase::FencingRollback
                        | ReceiptPhase::Terminal(_),
                    ) => true,
                    (
                        ReceiptPhase::Executing,
                        ReceiptPhase::Executing
                        | ReceiptPhase::FencingRollback
                        | ReceiptPhase::Terminal(_),
                    ) => true,
                    (
                        ReceiptPhase::FencingRollback,
                        ReceiptPhase::FencingRollback | ReceiptPhase::Terminal(_),
                    ) => true,
                    (ReceiptPhase::Terminal(left), ReceiptPhase::Terminal(right)) => left == right,
                    (_, ReceiptPhase::Superseded { by })
                        if previous.operation == original.operation =>
                    {
                        successor == Some(by)
                            && !matches!(
                                previous.phase,
                                ReceiptPhase::Terminal(_) | ReceiptPhase::Superseded { .. }
                            )
                    }
                    _ => false,
                }
        } else {
            let crossed = !crossed_successor
                && previous.operation == original.operation
                && matches!(previous.phase, ReceiptPhase::Superseded { by } if by == next.operation)
                && successor == Some(next.operation)
                && next.phase == ReceiptPhase::Admitted
                && next.receipt == terminal.receipt;
            crossed_successor |= crossed;
            crossed
        };
        if let ReceiptPhase::Terminal(receipt) = next.phase {
            check(
                receipt.valid()
                    && receipt.operation == next.operation
                    && receipt.receipt == next.receipt,
                "receipt_history_terminal_identity",
            )?;
        }
        regressions += usize::from(!transition_valid);
        previous = next;
    }
    check(
        previous.phase == ReceiptPhase::Terminal(*terminal)
            && crossed_successor == successor.is_some(),
        "receipt_history_finality",
    )?;
    Ok(regressions)
}
