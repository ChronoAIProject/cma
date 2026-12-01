use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(deny_unknown_fields, bound(deserialize = "'de: 'a"))]
pub(crate) struct TerminalReceipt<'a> {
    pub operation: &'a str,
    pub receipt: &'a str,
    pub resource: &'a str,
    pub state: &'a str,
    pub status: u16,
    pub body_sha256: &'a str,
}

impl TerminalReceipt<'_> {
    pub(super) fn valid(self) -> bool {
        [self.operation, self.receipt, self.resource, self.state]
            .into_iter()
            .all(id)
            && (100..=599).contains(&self.status)
            && digest(self.body_sha256)
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields, bound(deserialize = "'de: 'a"))]
pub(crate) struct PublicAttempt<'a> {
    pub attempt: &'a str,
    pub key: &'a str,
    pub request_sha256: &'a str,
    pub served_by: Witness<'a, &'a str>,
    pub response: Witness<'a, AttemptResponse<'a>>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields, bound(deserialize = "'de: 'a"))]
pub(crate) struct AttemptResponse<'a> {
    pub status: u16,
    pub operation: Option<&'a str>,
    pub receipt: Option<&'a str>,
    pub resource: Option<&'a str>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields, bound(deserialize = "'de: 'a"))]
pub(crate) struct Effects<'a> {
    pub operation: &'a str,
    pub subjects: Vec<&'a str>,
    pub applied_effects: Vec<&'a str>,
    pub extra_quota_or_charge_count: u64,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields, bound(deserialize = "'de: 'a"))]
pub(crate) struct PublicReplay<'a> {
    pub same_request: Vec<PublicAttempt<'a>>,
    pub changed_request: PublicAttempt<'a>,
    pub durable_terminal: Witness<'a, TerminalReceipt<'a>>,
    pub terminal_reads: Vec<Witness<'a, TerminalReceipt<'a>>>,
    pub effects: Witness<'a, Effects<'a>>,
}

impl PublicReplay<'_> {
    pub(super) fn evaluate(&self, scope: &str) -> Verdict<Value> {
        let terminal = self.durable_terminal.require(scope, Source::Mongo)?;
        check(terminal.valid(), "durable_terminal_receipt")?;
        let effects = self.effects.require(scope, Source::Runtime)?;
        independent(self.durable_terminal.evidence, self.effects.evidence)?;
        let [first, ..] = self.same_request.as_slice() else {
            return Err(Issue::Missing("public_attempts"));
        };
        check(self.same_request.len() == 20, "legal_submission_count")?;
        check(
            id(first.key) && digest(first.request_sha256),
            "original_request",
        )?;
        let mut replicas = BTreeSet::new();
        let mut attempts = BTreeSet::new();
        for attempt in &self.same_request {
            attempt.observe(scope, &mut attempts, &mut replicas)?;
            let response = &attempt.response.value;
            check(
                attempt.key == first.key
                    && attempt.request_sha256 == first.request_sha256
                    && (200..300).contains(&response.status)
                    && response.operation == Some(terminal.operation)
                    && response.receipt == Some(terminal.receipt)
                    && response.resource == Some(terminal.resource),
                "same_request_receipt",
            )?;
        }
        check(replicas.len() == 3, "distinct_am_count")?;
        let mut changed_replica = BTreeSet::new();
        let changed = &self.changed_request;
        changed.observe(scope, &mut attempts, &mut changed_replica)?;
        check(
            changed.key == first.key
                && digest(changed.request_sha256)
                && changed.request_sha256 != first.request_sha256
                && changed.response.value.status == 422
                && changed.response.value.operation.is_none()
                && changed.response.value.receipt.is_none()
                && changed.response.value.resource.is_none(),
            "mismatch_refused_422_count",
        )?;
        check(
            effects.operation == terminal.operation
                && effects.subjects == [terminal.resource]
                && effects.applied_effects.len() == 1
                && id(effects.applied_effects[0])
                && effects.extra_quota_or_charge_count == 0,
            "independent_effect_count",
        )?;
        verify_terminal_reads(scope, terminal, &self.terminal_reads)?;

        Ok(json!({
            "legal_submission_count": self.same_request.len(),
            "distinct_am_count": replicas.len(),
            "authorized_effect_count": effects.applied_effects.len(),
            "distinct_logical_resource_count": effects.subjects.len(),
            "mismatch_refused_422_count": 1,
            "terminal_replay_count": self.terminal_reads.len(),
            "terminal_receipt_sha256": terminal.body_sha256,
            "all_terminal_receipts_identical": true,
            "extra_quota_or_charge_count": effects.extra_quota_or_charge_count,
        }))
    }
}

impl<'a> PublicAttempt<'a> {
    fn observe(
        &self,
        scope: &str,
        attempts: &mut BTreeSet<&'a str>,
        replicas: &mut BTreeSet<&'a str>,
    ) -> Verdict<()> {
        let replica = *self.served_by.require(scope, Source::Operator)?;
        self.response.require(scope, Source::PublicReceipt)?;
        independent(self.served_by.evidence, self.response.evidence)?;
        check(
            id(self.attempt) && attempts.insert(self.attempt) && id(replica),
            "attempt_identity",
        )?;
        replicas.insert(replica);
        Ok(())
    }
}

fn verify_terminal_reads(
    scope: &str,
    original: &TerminalReceipt<'_>,
    reads: &[Witness<'_, TerminalReceipt<'_>>],
) -> Verdict<()> {
    if reads.is_empty() {
        return Err(Issue::Missing("terminal_replays"));
    }
    for replay in reads {
        check(
            replay.require(scope, Source::PublicReceipt)? == original,
            "terminal_receipt_identical",
        )?;
    }
    Ok(())
}

pub(crate) const OPERATION_SUFFIXES: &[&str] = &[
    "warm_create",
    "cold_create",
    "workspace_create",
    "workspace_delete_active",
    "workspace_delete_paused",
    "agent_create",
    "turn_admit",
    "turn_interrupt",
    "agent_stop",
    "agent_restart",
    "agent_delete",
    "agent_delete_paused",
    "pause_manual",
    "pause_idle",
    "revive_manual",
    "revive_message",
    "update_active",
    "update_paused",
    "retire",
    "account_erasure",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OperationIdentity<'a> {
    Public {
        key: &'a str,
        request_sha256: &'a str,
    },
    Internal {
        durable_operation: &'a str,
        input_sha256: &'a str,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Admission<'a> {
    pub request: OperationIdentity<'a>,
    pub operation: &'a str,
    pub receipt: &'a str,
    pub deadline_ns: Option<u64>,
}

pub(crate) struct ReplayEffects<'a> {
    pub operation: &'a str,
    pub effect_ids: &'a [&'a str],
    pub unauthorized_state_changed: bool,
}

pub(crate) struct FollowupReplay<'a> {
    pub prior_terminal: EvidenceRef<'a>,
    pub replay: &'a OperationReplay<'a>,
}

pub(crate) struct OperationReplay<'a> {
    pub original: Witness<'a, Admission<'a>>,
    pub retries: &'a [Witness<'a, Admission<'a>>],
    pub settled: Witness<'a, TerminalReceipt<'a>>,
    pub terminal_replays: &'a [Witness<'a, TerminalReceipt<'a>>],
    pub effects: Witness<'a, ReplayEffects<'a>>,
    pub reconciliation: &'a Reconciliation<'a>,
    pub successor: Option<&'a str>,
    pub stale_authority: Option<&'a AuthorityTrial<'a>>,
    pub followup: Option<FollowupReplay<'a>>,
}

pub(crate) struct ReplayExpectation<'a> {
    pub suffix: &'a str,
    pub durable_deadline: bool,
    pub terminal_state: &'a str,
    pub superseded: bool,
    pub effect_count: usize,
    pub needs_stale_authority: bool,
    pub followup_terminal_state: Option<&'a str>,
}

pub(crate) fn check_operation_replay(
    expected: &ReplayExpectation<'_>,
    trials: &[OperationReplay<'_>],
) -> Verdict<Vec<Value>> {
    check(
        OPERATION_SUFFIXES.contains(&expected.suffix),
        "operation_replay_variant",
    )?;
    if trials.len() < 3 {
        return Err(Issue::Missing("operation_replay_trials"));
    }
    let mut logical_operations = BTreeSet::new();
    let mut scopes = BTreeSet::new();
    trials
        .iter()
        .map(|trial| {
            check(
                logical_operations.insert(trial.original.value.operation),
                "distinct_operation_trials",
            )?;
            let scope = trial.original.evidence.scope;
            check(scopes.insert(scope), "independent_operation_trials")?;
            let primary = trial.evaluate(scope, expected)?;
            match (
                expected.suffix,
                expected.followup_terminal_state,
                &trial.followup,
            ) {
                ("update_paused", Some(terminal_state), Some(followup)) => {
                    followup.prior_terminal.require(scope, Source::Mongo)?;
                    check(
                        followup.prior_terminal == trial.settled.evidence
                            && followup.replay.original.value.operation
                                != trial.original.value.operation
                            && matches!(
                                followup.replay.original.value.request,
                                OperationIdentity::Internal { .. }
                            )
                            && followup.replay.followup.is_none(),
                        "paused_update_followup_lineage",
                    )?;
                    let expectation = ReplayExpectation {
                        suffix: "update_active",
                        terminal_state,
                        durable_deadline: true,
                        superseded: false,
                        effect_count: 1,
                        needs_stale_authority: expected.needs_stale_authority,
                        followup_terminal_state: None,
                    };
                    followup.replay.evaluate(scope, &expectation)?;
                }
                ("update_paused", _, _) => return Err(Issue::Missing("paused_update_followup")),
                (_, None, None) => {}
                _ => return Err(Issue::Contradiction("unexpected_followup")),
            }
            Ok(primary)
        })
        .collect()
}

impl OperationReplay<'_> {
    fn evaluate(&self, scope: &str, expected: &ReplayExpectation<'_>) -> Verdict<Value> {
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
            id(original.operation)
                && id(original.receipt)
                && expected.durable_deadline == original.deadline_ns.is_some()
                && original.deadline_ns != Some(0),
            "original_admission",
        )?;
        if self.retries.is_empty() {
            return Err(Issue::Missing("operation_replay_admissions"));
        }
        for retry in self.retries {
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
            verify_terminal_reads(scope, terminal, self.terminal_replays)?;
        } else {
            if self.terminal_replays.is_empty() {
                return Err(Issue::Missing("operation_replay_terminal_reads"));
            }
            for replay in self.terminal_replays {
                check(
                    replay.require(scope, Source::Mongo)? == terminal,
                    "terminal_receipt_identical",
                )?;
            }
        }
        if expected.needs_stale_authority && self.stale_authority.is_none() {
            return Err(Issue::Missing("operation_stale_authority"));
        }
        if let Some(stale) = self.stale_authority {
            check(
                stale.current.operation == terminal.operation
                    && stale.settled.value == *terminal
                    && (!expected.superseded || stale.original.operation == original.operation),
                "operation_stale_authority_lineage",
            )?;
            stale.verify(scope, terminal.state)?;
        }
        let effects = self.effects.require(scope, Source::Runtime)?;
        independent(self.settled.evidence, self.effects.evidence)?;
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
            "receipt_state_regressions": 0,
            "unauthorized_state_mutation_count": 0,
        }))
    }
}
