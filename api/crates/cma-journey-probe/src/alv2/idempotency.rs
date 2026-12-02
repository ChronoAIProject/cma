//! Evaluates observations already authenticated and scoped by the evidence reader.
use serde_json::{json, Value};
use std::collections::BTreeSet;

mod authority;
mod common;
mod projection;
mod replay;
mod settlement;
mod stream;
#[cfg(test)]
mod tests;

pub(crate) use authority::AuthorityTrial;
#[cfg(test)]
pub(crate) use authority::{OriginalAuthority, StaleDecision, Successor};
pub(crate) use common::{cases, run, validate_bundle_case};
pub(crate) use projection::{
    project_operation_replay, project_trial, read_projection, read_replay_projection,
    PROJECTION_LOCATOR,
};
pub(crate) use replay::{
    check_operation_replay, OperationIdentity, OperationReplay, PublicReplay, ReceiptPhase,
    ReplayExpectation, TerminalReceipt,
};
#[cfg(test)]
pub(crate) use replay::{
    Admission, AttemptResponse, Effects, PublicAttempt, ReceiptTransition, ReplayEffects,
};
pub(crate) use settlement::{Compensation, RuntimeRecovery};
#[cfg(test)]
pub(crate) use settlement::{
    CredentialSettlement, DelayedIssuance, LocalRelease, RetirementDisposition, RuntimeEffect,
    RuntimeLedger, RuntimeUncertainty, SettlementAttempt,
};
pub(crate) use stream::{observe_handoff, LiveStream, Reconnect};
#[cfg(test)]
pub(crate) use stream::{observe_live_stream, Handoff, LogWitness, OutputUnit};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Case {
    ReplayCreate,
    ReplayMessage,
    RepositoryReceipt,
    SessionReceipt,
    LocalSlotRelease,
    CredentialRetirement,
    DelayedCredentialRetirement,
    StaleAuthorityPause,
    StaleAuthorityRetire,
    SseResume,
}

const fn conformance_cases() -> [Case; 10] {
    use Case::*;
    [
        ReplayCreate,
        ReplayMessage,
        RepositoryReceipt,
        SessionReceipt,
        LocalSlotRelease,
        CredentialRetirement,
        DelayedCredentialRetirement,
        StaleAuthorityPause,
        StaleAuthorityRetire,
        SseResume,
    ]
}

impl Case {
    #[cfg(test)]
    pub(crate) const fn row(self) -> &'static str {
        use Case::*;
        match self {
            ReplayCreate | ReplayMessage => "8.3-1",
            RepositoryReceipt | SessionReceipt => "8.3-2",
            LocalSlotRelease | CredentialRetirement | DelayedCredentialRetirement => "8.3-3",
            StaleAuthorityPause | StaleAuthorityRetire => "8.3-4",
            SseResume => "8.3-5",
        }
    }

    pub(crate) const fn variant(self) -> &'static str {
        use Case::*;
        match self {
            ReplayCreate => "replay_create",
            ReplayMessage => "replay_message",
            RepositoryReceipt => "repository_receipt",
            SessionReceipt => "session_receipt",
            LocalSlotRelease => "local_slot_release",
            CredentialRetirement => "credential_retirement",
            DelayedCredentialRetirement => "delayed_credential_retirement",
            StaleAuthorityPause => "stale_authority_pause",
            StaleAuthorityRetire => "stale_authority_retire",
            SseResume => "sse_resume",
        }
    }

    #[cfg(test)]
    pub(crate) const fn required_trials(self) -> usize {
        3
    }

    #[cfg(test)]
    pub(crate) const fn required_realism_per_row(self) -> usize {
        1
    }

    pub(crate) const fn fixture_kind(self) -> &'static str {
        use Case::*;
        match self {
            ReplayCreate | ReplayMessage => "other_approved",
            RepositoryReceipt | SessionReceipt => "runtime_response_uncertain",
            LocalSlotRelease | CredentialRetirement => "outbox_compensation_replay",
            DelayedCredentialRetirement => "issuer_delayed",
            StaleAuthorityPause | StaleAuthorityRetire => "runtime_authority_conformance",
            SseResume => "stream_reconnect_drain",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Source {
    Client,
    PublicReceipt,
    Mongo,
    Runtime,
    Operator,
    NyxId,
    Gateway,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(deny_unknown_fields, bound(deserialize = "'de: 'a"))]
pub(crate) struct EvidenceRef<'a> {
    pub source: Source,
    pub source_ref: &'a str,
    pub artifact: &'a str,
    pub locator: &'a str,
    pub scope: &'a str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Issue {
    Missing(&'static str),
    Contradiction(&'static str),
}

type Verdict<T> = Result<T, Issue>;

#[derive(serde::Deserialize)]
#[serde(
    deny_unknown_fields,
    bound(deserialize = "'de: 'a, T: serde::Deserialize<'de>")
)]
pub(crate) struct Witness<'a, T> {
    pub evidence: EvidenceRef<'a>,
    pub value: T,
}

impl<'a, T> Witness<'a, T> {
    fn require(&self, scope: &str, source: Source) -> Verdict<&T> {
        self.evidence.require(scope, source)?;
        Ok(&self.value)
    }
}

impl EvidenceRef<'_> {
    fn require(&self, scope: &str, source: Source) -> Verdict<()> {
        check(
            id(scope) && self.scope == scope && self.source == source && id(self.source_ref),
            "witness_scope_or_source",
        )?;
        check(
            digest(self.artifact) && !self.locator.chars().any(char::is_control),
            "witness_artifact",
        )
    }
}

/// Each entry represents a complete before/settled comparison by the common
/// reconciler, with references to both independently authenticated records.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields, bound(deserialize = "'de: 'a"))]
pub(crate) struct Comparison<'a> {
    pub before: EvidenceRef<'a>,
    pub settled: EvidenceRef<'a>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields, bound(deserialize = "'de: 'a"))]
pub(crate) struct Reconciliation<'a> {
    pub mongo: Comparison<'a>,
    pub runtime: Comparison<'a>,
    pub kubernetes: Comparison<'a>,
    pub nyxid: Comparison<'a>,
    pub gateway: Comparison<'a>,
}

impl Reconciliation<'_> {
    fn check(&self, scope: &str) -> Verdict<()> {
        let mut artifacts = BTreeSet::new();
        for (comparison, source) in [
            (&self.mongo, Source::Mongo),
            (&self.runtime, self.runtime.before.source),
            (&self.kubernetes, Source::Operator),
            (&self.nyxid, Source::NyxId),
            (&self.gateway, Source::Gateway),
        ] {
            for witness in [comparison.before, comparison.settled] {
                witness.require(scope, source)?;
                check(
                    artifacts.insert((witness.artifact, witness.locator)),
                    "independent_reconciliation",
                )?;
            }
        }
        check(
            matches!(
                self.runtime.before.source,
                Source::Runtime | Source::Operator
            ),
            "runtime_or_physical_absence",
        )
    }
}

#[derive(PartialEq, Eq, serde::Deserialize)]
#[serde(deny_unknown_fields, bound(deserialize = "'de: 'a"))]
pub(crate) struct Counter<'a> {
    pub witness: EvidenceRef<'a>,
    pub clock_id: &'a str,
    pub ticks_ns: u64,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields, bound(deserialize = "'de: 'a"))]
pub(crate) struct Interval<'a> {
    pub start: Counter<'a>,
    pub end: Counter<'a>,
}

impl Interval<'_> {
    fn elapsed(&self, scope: &str, source: Source) -> Verdict<u64> {
        self.start.witness.require(scope, source)?;
        self.end.witness.require(scope, source)?;
        check(
            id(self.start.clock_id) && self.start.clock_id == self.end.clock_id,
            "same_clock",
        )?;
        self.end
            .ticks_ns
            .checked_sub(self.start.ticks_ns)
            .ok_or(Issue::Contradiction("time_order"))
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields, bound(deserialize = "'de: 'a"))]
#[serde(tag = "kind", content = "observations", rename_all = "snake_case")]
pub(crate) enum Trial<'a> {
    Public(PublicReplay<'a>),
    Runtime(RuntimeRecovery<'a>),
    Compensation(Compensation<'a>),
    Authority(AuthorityTrial<'a>),
    Streaming(LiveStream<'a>),
}

/// Narrow input from the common reader. The reader verifies candidate, lane,
/// subject scope, fault receipts and completeness before exposing a trial here.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields, bound(deserialize = "'de: 'a"))]
pub(crate) struct TrialContext<'a> {
    pub scope: &'a str,
    pub fixture: EvidenceRef<'a>,
    pub fixture_kind: &'a str,
    pub reconciliation: Reconciliation<'a>,
    pub trial: Trial<'a>,
    pub model: Option<ModelActivity<'a>>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields, bound(deserialize = "'de: 'a"))]
pub(crate) struct ModelActivity<'a> {
    pub subject: &'a str,
    pub operation: &'a str,
    pub turn: u64,
    pub provider: &'a str,
    pub started: EvidenceRef<'a>,
    pub output: EvidenceRef<'a>,
    pub terminal: EvidenceRef<'a>,
}

pub(crate) fn validate(case: Case, context: &TrialContext<'_>, realism: bool) -> Verdict<Value> {
    use Case::*;
    let scope = context.scope;
    context.fixture.require(scope, Source::Operator)?;
    if !realism {
        check(context.fixture_kind == case.fixture_kind(), "fixture_kind")?;
    }
    context.reconciliation.check(scope)?;
    match (case, &context.trial) {
        (ReplayCreate | ReplayMessage, Trial::Public(trial)) => trial.evaluate(scope),
        (RepositoryReceipt | SessionReceipt, Trial::Runtime(trial)) => trial.evaluate(scope, case),
        (
            LocalSlotRelease | CredentialRetirement | DelayedCredentialRetirement,
            Trial::Compensation(trial),
        ) => trial.evaluate(scope, case),
        (StaleAuthorityPause | StaleAuthorityRetire, Trial::Authority(trial)) => {
            trial.evaluate(scope, case)
        }
        (SseResume, Trial::Streaming(trial)) => stream::evaluate_stream(scope, trial, !realism),
        _ => Err(Issue::Contradiction("case_variant")),
    }
}

fn id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 192
        && value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b':' | b'-'))
}

fn digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

fn check(condition: bool, key: &'static str) -> Verdict<()> {
    condition.then_some(()).ok_or(Issue::Contradiction(key))
}

fn independent(first: EvidenceRef<'_>, second: EvidenceRef<'_>) -> Verdict<()> {
    check(
        first.source != second.source
            && (first.artifact, first.locator) != (second.artifact, second.locator),
        "independent_source",
    )
}
