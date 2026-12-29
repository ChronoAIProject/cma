use std::{
    collections::{btree_map::Entry, BTreeMap, BTreeSet, VecDeque},
    sync::Barrier,
    thread,
    time::{Duration, Instant},
};

use cma_runtime_policy::{
    ContractError, Freshness, InstallResult, OperationPolicy, Projection, RegistryV1, Revision,
    RuntimePolicyReader, RuntimeSwitchKey, Scope, SnapshotCell, SnapshotVersion, SwitchValues,
    ValidatedSnapshot,
};
use uuid::Uuid;

const AUTHORITY_SCOPE: Scope = RuntimeSwitchKey::SandboxDetailTimings.spec().owner;
const CONSUMER_SCOPE: Scope = RuntimeSwitchKey::OutboundMessages.spec().owner;

fn version(revision: i64) -> SnapshotVersion {
    SnapshotVersion::v1(Uuid::from_u128(1), Revision::new(revision).unwrap())
}

fn values_for(scope: Scope, outbound: bool) -> SwitchValues {
    let mut values = RegistryV1::defaults(scope);
    values.insert(RuntimeSwitchKey::OutboundMessages, outbound);
    values
}

fn values(outbound: bool) -> SwitchValues {
    values_for(AUTHORITY_SCOPE, outbound)
}

fn snapshot(revision: i64, outbound: bool) -> ValidatedSnapshot {
    ValidatedSnapshot::from_effective(version(revision), AUTHORITY_SCOPE, values(outbound)).unwrap()
}

fn projection_template(epoch: u128, revision: i64, outbound: bool) -> Projection {
    let ver = SnapshotVersion::v1(Uuid::from_u128(epoch), Revision::new(revision).unwrap());
    let snap = ValidatedSnapshot::from_effective(
        ver,
        CONSUMER_SCOPE,
        values_for(CONSUMER_SCOPE, outbound),
    )
    .unwrap();
    Projection {
        version: snap.version().clone(),
        scope: snap.scope(),
        values: snap.values().clone(),
        digest: snap.digest().to_owned(),
        source_age_ms: 0,
        stale: false,
    }
}

#[derive(Debug, PartialEq, Eq)]
struct View {
    version: Option<SnapshotVersion>,
    values: SwitchValues,
    age: Option<Duration>,
    freshness: Freshness,
    outbound: bool,
}

fn observe(policy: &OperationPolicy) -> View {
    View {
        version: policy.version().cloned(),
        values: policy.values().clone(),
        age: policy.source_age(),
        freshness: policy.freshness(),
        outbound: policy.allows_new_outbound(),
    }
}

fn loaded(revision: i64, age: u64, stale: bool, outbound: bool) -> View {
    View {
        version: Some(version(revision)),
        values: values(outbound),
        age: Some(Duration::from_secs(age)),
        freshness: if stale {
            Freshness::Stale
        } else {
            Freshness::Fresh
        },
        outbound,
    }
}

#[test]
fn refresh_wins_against_an_older_read_failure_in_either_order() {
    let started = Instant::now();
    let first = started + Duration::from_secs(2);
    let failed_read = started + Duration::from_secs(3);
    let refreshed = started + Duration::from_secs(4);
    let cell = SnapshotCell::platform(AUTHORITY_SCOPE);
    cell.install(snapshot(1, true), first, Duration::from_secs(2))
        .unwrap();
    let before = cell.for_operation(refreshed);
    let rendezvous = Barrier::new(3);

    let during = thread::scope(|scope| {
        let refresh = scope.spawn(|| {
            rendezvous.wait();
            cell.install(snapshot(1, true), refreshed, Duration::ZERO)
        });
        let fail = scope.spawn(|| {
            rendezvous.wait();
            cell.mark_stale_since(failed_read);
        });
        rendezvous.wait();
        let during = cell.for_operation(refreshed);
        assert_eq!(refresh.join().unwrap(), Ok(InstallResult::Refreshed));
        fail.join().unwrap();
        during
    });

    let allowed = [
        loaded(1, 4, false, true),
        loaded(1, 4, true, true),
        loaded(1, 0, false, true),
    ];
    assert!(allowed.contains(&observe(&during)));
    assert_eq!(observe(&cell.for_operation(refreshed)), allowed[2]);
    assert_eq!(observe(&before), allowed[0]);
}

#[test]
fn lock_oracle_detects_marking_a_refresh_with_an_old_failure() {
    let failed_read = Instant::now();
    let refreshed = failed_read + Duration::from_secs(1);
    let cell = SnapshotCell::platform(AUTHORITY_SCOPE);
    cell.install(snapshot(1, true), failed_read, Duration::ZERO)
        .unwrap();
    assert_eq!(
        cell.install(snapshot(1, true), refreshed, Duration::ZERO),
        Ok(InstallResult::Refreshed)
    );

    // Control for a failure path that drops its read timestamp.
    cell.mark_stale();
    let actual = observe(&cell.for_operation(refreshed));
    assert_eq!(actual, loaded(1, 0, true, true));
    assert_ne!(actual, loaded(1, 0, false, true));
}

#[test]
fn concurrent_installs_keep_the_highest_revision_and_a_coherent_capture() {
    let now = Instant::now();
    let cell = SnapshotCell::platform(AUTHORITY_SCOPE);
    cell.install(snapshot(1, true), now, Duration::from_secs(2))
        .unwrap();
    let before = cell.for_operation(now);
    let rendezvous = Barrier::new(3);

    let (during, lower_result) = thread::scope(|scope| {
        let lower = scope.spawn(|| {
            rendezvous.wait();
            cell.install(snapshot(2, false), now, Duration::from_secs(6))
        });
        let higher = scope.spawn(|| {
            rendezvous.wait();
            cell.install(snapshot(3, true), now, Duration::from_secs(1))
        });
        rendezvous.wait();
        let during = cell.for_operation(now);
        assert_eq!(higher.join().unwrap(), Ok(InstallResult::Installed));
        (during, lower.join().unwrap())
    });

    let original = loaded(1, 2, false, true);
    let winner = loaded(3, 1, false, true);
    let capture = observe(&during);
    match lower_result {
        Ok(InstallResult::Installed) => {
            assert!(
                capture == original || capture == loaded(2, 6, false, false) || capture == winner
            );
        }
        Err(ContractError::OlderRevision) => {
            assert!(capture == original || capture == winner);
        }
        result => panic!("unexpected lower revision result {result:?}"),
    }
    assert_eq!(observe(&cell.for_operation(now)), winner);
    assert_eq!(observe(&before), original);
}

#[test]
fn concurrent_refresh_and_tied_failure_admit_only_coupled_linearizations() {
    let started = Instant::now();
    let first = started + Duration::from_secs(2);
    let refreshed = started + Duration::from_secs(4);
    let before_fresh = loaded(1, 4, false, true);
    let before_stale = loaded(1, 4, true, true);
    let refreshed_fresh = loaded(1, 0, false, true);
    let refreshed_stale = loaded(1, 0, true, true);

    for _ in 0..32 {
        let cell = SnapshotCell::platform(AUTHORITY_SCOPE);
        cell.install(snapshot(1, true), first, Duration::from_secs(2))
            .unwrap();
        let before = cell.for_operation(refreshed);
        let rendezvous = Barrier::new(3);

        let during = thread::scope(|scope| {
            let refresh = scope.spawn(|| {
                rendezvous.wait();
                cell.install(snapshot(1, true), refreshed, Duration::ZERO)
            });
            let fail = scope.spawn(|| {
                rendezvous.wait();
                // Exact tie with refreshed authority_at = refreshed - 0 = refreshed.
                cell.mark_stale_since(refreshed);
            });
            rendezvous.wait();
            let during = cell.for_operation(refreshed);
            assert_eq!(refresh.join().unwrap(), Ok(InstallResult::Refreshed));
            fail.join().unwrap();
            during
        });

        let final_view = observe(&cell.for_operation(refreshed));
        let during_view = observe(&during);
        if final_view == refreshed_fresh {
            assert!(
                during_view == before_fresh
                    || during_view == before_stale
                    || during_view == refreshed_fresh,
                "illegal during view {during_view:?} when tied failure preceded refresh"
            );
        } else {
            assert_eq!(final_view, refreshed_stale);
            assert!(
                during_view == before_fresh
                    || during_view == refreshed_fresh
                    || during_view == refreshed_stale,
                "illegal during view {during_view:?} when refresh preceded tied failure"
            );
        }
        assert_eq!(observe(&before), before_fresh);
    }
}

#[test]
fn concurrent_same_revision_preemption_race_admits_only_exact_linearizations() {
    let origin = Instant::now();
    let initial_obs = origin + Duration::from_secs(5);
    let fast_obs = origin + Duration::from_secs(8);
    let slow_obs = origin + Duration::from_secs(10);
    let initial_view = loaded(1, 10, false, true);
    let slow_view = loaded(1, 9, false, true);
    let fast_view = loaded(1, 4, false, true);

    for _ in 0..32 {
        let cell = SnapshotCell::platform(AUTHORITY_SCOPE);
        cell.install(snapshot(1, true), initial_obs, Duration::from_secs(5))
            .unwrap();
        let before = cell.for_operation(slow_obs);
        let rendezvous = Barrier::new(3);

        let (during, slow_res, fast_res) = thread::scope(|scope| {
            // Started at t=1, observed at t=10 -> authority_at=1, age=9.
            let slow_older = scope.spawn(|| {
                rendezvous.wait();
                cell.install(snapshot(1, true), slow_obs, Duration::from_secs(9))
            });
            // Started at t=6, observed at t=8 -> authority_at=6 (newer), age=2.
            let fast_newer = scope.spawn(|| {
                rendezvous.wait();
                cell.install(snapshot(1, true), fast_obs, Duration::from_secs(2))
            });
            rendezvous.wait();
            let during = cell.for_operation(slow_obs);
            (
                during,
                slow_older.join().unwrap(),
                fast_newer.join().unwrap(),
            )
        });

        let during_view = observe(&during);
        let final_view = observe(&cell.for_operation(slow_obs));
        match (slow_res, fast_res) {
            (Ok(InstallResult::Refreshed), Ok(InstallResult::Unchanged)) => {
                assert!(during_view == initial_view || during_view == slow_view);
                assert_eq!(final_view, slow_view);
            }
            (Ok(InstallResult::Unchanged), Ok(InstallResult::Refreshed)) => {
                assert!(during_view == initial_view || during_view == fast_view);
                assert_eq!(final_view, fast_view);
            }
            other => panic!("unexpected same-revision race results {other:?}"),
        }
        assert_eq!(observe(&before), initial_view);
    }
}

#[derive(Debug, Clone, Copy)]
enum Action {
    EarlyFailure,
    LateFailure,
    Refresh,
    Advance,
    Replay,
    Capture,
}

const ACTIONS: [Action; 6] = [
    Action::EarlyFailure,
    Action::LateFailure,
    Action::Refresh,
    Action::Advance,
    Action::Replay,
    Action::Capture,
];

#[test]
fn bounded_orders_preserve_authority_and_prior_captures() {
    let mut pending = VecDeque::from([Vec::new()]);
    let mut checked = 0;
    while let Some(sequence) = pending.pop_front() {
        check_order(&sequence, false);
        checked += 1;
        if sequence.len() < 4 {
            for action in ACTIONS {
                let mut next = sequence.clone();
                next.push(action);
                pending.push_back(next);
            }
        }
    }
    // Six actions, including retries, to depth four. Every prefix is replayed.
    assert_eq!(checked, 1_555);
}

#[test]
#[should_panic(expected = "policy state after [Refresh, EarlyFailure]")]
fn order_oracle_detects_a_late_failure_replay() {
    check_order(&[Action::Refresh, Action::EarlyFailure], true);
}

fn check_order(sequence: &[Action], drop_failure_timestamp: bool) {
    let start = Instant::now();
    let at = |seconds| start + Duration::from_secs(seconds);
    let cell = SnapshotCell::platform(AUTHORITY_SCOPE);
    cell.install(snapshot(1, true), at(4), Duration::from_secs(3))
        .unwrap();
    // Independent fixture state. The authority timestamp is 1, 5 or 6.
    let mut revision = 1;
    let mut authority_at = 1;
    let mut stale = false;
    let mut captured = Vec::new();

    for (index, action) in sequence.iter().enumerate() {
        let prefix = &sequence[..=index];
        match action {
            Action::EarlyFailure | Action::LateFailure => {
                let began_at = match action {
                    Action::EarlyFailure => 3,
                    _ => 5,
                };
                if drop_failure_timestamp {
                    cell.mark_stale();
                } else {
                    cell.mark_stale_since(at(began_at));
                }
                stale |= authority_at <= began_at;
            }
            Action::Refresh => {
                let actual = cell.install(snapshot(1, true), at(5), Duration::ZERO);
                let expected = match (revision, authority_at) {
                    (2, _) => Err(ContractError::OlderRevision),
                    (1, 5) => Ok(InstallResult::Unchanged),
                    _ => {
                        authority_at = 5;
                        stale = false;
                        Ok(InstallResult::Refreshed)
                    }
                };
                assert_eq!(actual, expected, "refresh after {prefix:?}");
            }
            Action::Advance => {
                let actual = cell.install(snapshot(2, false), at(6), Duration::ZERO);
                let expected = if revision == 2 {
                    Ok(InstallResult::Unchanged)
                } else {
                    revision = 2;
                    authority_at = 6;
                    stale = false;
                    Ok(InstallResult::Installed)
                };
                assert_eq!(actual, expected, "advance after {prefix:?}");
            }
            Action::Replay => {
                let actual = cell.install(snapshot(1, true), at(4), Duration::from_secs(3));
                let expected = if revision == 2 {
                    Err(ContractError::OlderRevision)
                } else {
                    Ok(InstallResult::Unchanged)
                };
                assert_eq!(actual, expected, "replay after {prefix:?}");
            }
            Action::Capture => {
                let expected = loaded(revision, 7 - authority_at, stale, revision == 1);
                captured.push((cell.for_operation(at(7)), expected));
            }
        }
        for (capture, expected) in &captured {
            assert_eq!(&observe(capture), expected, "capture after {prefix:?}");
        }
        let expected = loaded(revision, 7 - authority_at, stale, revision == 1);
        assert_eq!(
            observe(&cell.for_operation(at(7))),
            expected,
            "policy state after {prefix:?}",
        );
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum FullAction {
    SameRevStaleEqualAuth,
    SameRevFreshObs12Auth2,
    SameRevYoungerStaleObs20Auth5,
    SameRevObs14Auth10Fresh,
    SameRevFreshTieAuth5,
    HigherRev2EarlyObs8Stale,
    Rev2FreshObs12Auth10,
    Rev1ConflictOutboundFalse,
    ForeignEpochRev3,
    FailSince4s,
    FailSince10s,
    FailUnconditional,
}

const FULL_ACTIONS: [FullAction; 12] = [
    FullAction::SameRevStaleEqualAuth,
    FullAction::SameRevFreshObs12Auth2,
    FullAction::SameRevYoungerStaleObs20Auth5,
    FullAction::SameRevObs14Auth10Fresh,
    FullAction::SameRevFreshTieAuth5,
    FullAction::HigherRev2EarlyObs8Stale,
    FullAction::Rev2FreshObs12Auth10,
    FullAction::Rev1ConflictOutboundFalse,
    FullAction::ForeignEpochRev3,
    FullAction::FailSince4s,
    FullAction::FailSince10s,
    FullAction::FailUnconditional,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct FullState {
    revision: i64,
    outbound: bool,
    observed_at_s: u64,
    source_age_s: u64,
    stale: bool,
}

impl FullState {
    fn authority_at_s(self) -> u64 {
        self.observed_at_s - self.source_age_s
    }

    fn with_stale(mut self, stale: bool) -> Self {
        self.stale = stale;
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum OutcomeTag {
    Installed,
    Refreshed,
    MarkedStale,
    Unchanged,
    EpochMismatch,
    OlderRevision,
    RevisionMismatch,
}

fn outcome_tag(result: Result<InstallResult, ContractError>) -> OutcomeTag {
    match result {
        Ok(InstallResult::Installed) => OutcomeTag::Installed,
        Ok(InstallResult::Refreshed) => OutcomeTag::Refreshed,
        Ok(InstallResult::MarkedStale) => OutcomeTag::MarkedStale,
        Ok(InstallResult::Unchanged) => OutcomeTag::Unchanged,
        Err(ContractError::EpochMismatch) => OutcomeTag::EpochMismatch,
        Err(ContractError::OlderRevision) => OutcomeTag::OlderRevision,
        Err(ContractError::RevisionMismatch) => OutcomeTag::RevisionMismatch,
        other => panic!("unexpected installation outcome {other:?}"),
    }
}

struct FullTemplates {
    rev1_on: Projection,
    rev2_off: Projection,
    rev1_off: Projection,
    epoch2_rev3_on: Projection,
}

impl FullTemplates {
    fn new() -> Self {
        Self {
            rev1_on: projection_template(1, 1, true),
            rev2_off: projection_template(1, 2, false),
            rev1_off: projection_template(1, 1, false),
            epoch2_rev3_on: projection_template(2, 3, true),
        }
    }

    fn apply(
        &self,
        cell: &SnapshotCell,
        origin: Instant,
        action: FullAction,
    ) -> Option<Result<InstallResult, ContractError>> {
        let at = |secs: u64| origin + Duration::from_secs(secs);
        let install = |template: &Projection, obs_s: u64, age_s: u64, stale: bool| {
            let mut proj = template.clone();
            proj.source_age_ms = 0;
            proj.stale = stale;
            cell.install_projection(proj, at(obs_s), Duration::from_secs(age_s))
        };
        match action {
            FullAction::SameRevStaleEqualAuth => Some(install(&self.rev1_on, 15, 15, true)),
            FullAction::SameRevFreshObs12Auth2 => Some(install(&self.rev1_on, 12, 10, false)),
            FullAction::SameRevYoungerStaleObs20Auth5 => Some(install(&self.rev1_on, 20, 15, true)),
            FullAction::SameRevObs14Auth10Fresh => Some(install(&self.rev1_on, 14, 4, false)),
            FullAction::SameRevFreshTieAuth5 => Some(install(&self.rev1_on, 25, 20, false)),
            FullAction::HigherRev2EarlyObs8Stale => Some(install(&self.rev2_off, 8, 0, true)),
            FullAction::Rev2FreshObs12Auth10 => Some(install(&self.rev2_off, 12, 2, false)),
            FullAction::Rev1ConflictOutboundFalse => Some(install(&self.rev1_off, 25, 0, false)),
            FullAction::ForeignEpochRev3 => Some(install(&self.epoch2_rev3_on, 25, 0, true)),
            FullAction::FailSince4s => {
                cell.mark_stale_since(at(4));
                None
            }
            FullAction::FailSince10s => {
                cell.mark_stale_since(at(10));
                None
            }
            FullAction::FailUnconditional => {
                cell.mark_stale();
                None
            }
        }
    }
}

fn step_full_oracle(
    state: FullState,
    action: FullAction,
) -> (FullState, Option<Result<InstallResult, ContractError>>) {
    let apply_install =
        |epoch: u128, rev: i64, outbound: bool, obs_s: u64, age_s: u64, stale: bool| {
            if epoch != 1 {
                return (state, Err(ContractError::EpochMismatch));
            }
            if rev < state.revision {
                return (state, Err(ContractError::OlderRevision));
            }
            if rev > state.revision {
                return (
                    FullState {
                        revision: rev,
                        outbound,
                        observed_at_s: obs_s,
                        source_age_s: age_s,
                        stale,
                    },
                    Ok(InstallResult::Installed),
                );
            }
            if outbound != state.outbound {
                return (state, Err(ContractError::RevisionMismatch));
            }
            if obs_s < state.observed_at_s {
                return (state, Ok(InstallResult::Unchanged));
            }
            let current_age = state.source_age_s + (obs_s - state.observed_at_s);
            if age_s < current_age {
                (
                    FullState {
                        revision: rev,
                        outbound,
                        observed_at_s: obs_s,
                        source_age_s: age_s,
                        stale,
                    },
                    Ok(InstallResult::Refreshed),
                )
            } else if stale && !state.stale {
                (state.with_stale(true), Ok(InstallResult::MarkedStale))
            } else {
                (state, Ok(InstallResult::Unchanged))
            }
        };

    match action {
        FullAction::SameRevStaleEqualAuth => {
            let (next, res) = apply_install(1, 1, true, 15, 15, true);
            (next, Some(res))
        }
        FullAction::SameRevFreshObs12Auth2 => {
            let (next, res) = apply_install(1, 1, true, 12, 10, false);
            (next, Some(res))
        }
        FullAction::SameRevYoungerStaleObs20Auth5 => {
            let (next, res) = apply_install(1, 1, true, 20, 15, true);
            (next, Some(res))
        }
        FullAction::SameRevObs14Auth10Fresh => {
            let (next, res) = apply_install(1, 1, true, 14, 4, false);
            (next, Some(res))
        }
        FullAction::SameRevFreshTieAuth5 => {
            let (next, res) = apply_install(1, 1, true, 25, 20, false);
            (next, Some(res))
        }
        FullAction::HigherRev2EarlyObs8Stale => {
            let (next, res) = apply_install(1, 2, false, 8, 0, true);
            (next, Some(res))
        }
        FullAction::Rev2FreshObs12Auth10 => {
            let (next, res) = apply_install(1, 2, false, 12, 2, false);
            (next, Some(res))
        }
        FullAction::Rev1ConflictOutboundFalse => {
            let (next, res) = apply_install(1, 1, false, 25, 0, false);
            (next, Some(res))
        }
        FullAction::ForeignEpochRev3 => {
            let (next, res) = apply_install(2, 3, true, 25, 0, true);
            (next, Some(res))
        }
        FullAction::FailSince4s => (
            state.with_stale(state.stale || state.authority_at_s() <= 4),
            None,
        ),
        FullAction::FailSince10s => (
            state.with_stale(state.stale || state.authority_at_s() <= 10),
            None,
        ),
        FullAction::FailUnconditional => (state.with_stale(true), None),
    }
}

fn cell_matches_full_state(cell: &SnapshotCell, origin: Instant, expected: FullState) -> bool {
    let at_obs = origin + Duration::from_secs(expected.observed_at_s);
    let at_before_obs = at_obs - Duration::from_nanos(1);
    let at_limit = origin + Duration::from_secs(expected.authority_at_s() + 30);
    let past_limit = at_limit + Duration::from_nanos(1);
    let expected_version = version(expected.revision);
    let expected_values = values_for(CONSUMER_SCOPE, expected.outbound);
    let expected_freshness = if expected.stale {
        Freshness::Stale
    } else {
        Freshness::Fresh
    };

    let op_before = cell.for_operation(at_before_obs);
    let op_obs = cell.for_operation(at_obs);
    let op_limit = cell.for_operation(at_limit);
    let op_past = cell.for_operation(past_limit);

    // Probing at_obs - 1ns prevents equal-authority (observed_at, source_age) states from aliasing.
    op_before.source_age() == Some(Duration::from_secs(expected.source_age_s))
        && op_obs.version() == Some(&expected_version)
        && op_obs.values() == &expected_values
        && op_obs.source_age() == Some(Duration::from_secs(expected.source_age_s))
        && op_obs.freshness() == expected_freshness
        && op_obs.allows_new_outbound() == expected.outbound
        && op_limit.version() == Some(&expected_version)
        && op_limit.values() == &expected_values
        && op_limit.source_age() == Some(Duration::from_secs(30))
        && op_limit.freshness() == expected_freshness
        && op_limit.allows_new_outbound() == expected.outbound
        && op_past.version() == Some(&expected_version)
        && op_past.values() == &expected_values
        && op_past.source_age() == Some(Duration::new(30, 1))
        && op_past.freshness() == Freshness::Stale
        && !op_past.allows_new_outbound()
}

fn replay_full_cell(
    templates: &FullTemplates,
    origin: Instant,
    trace: &[FullAction],
) -> SnapshotCell {
    let cell = SnapshotCell::platform(CONSUMER_SCOPE);
    let mut initial = templates.rev1_on.clone();
    initial.source_age_ms = 0;
    initial.stale = false;
    assert_eq!(
        cell.install_projection(
            initial,
            origin + Duration::from_secs(10),
            Duration::from_secs(10),
        ),
        Ok(InstallResult::Installed)
    );
    for &action in trace {
        let _ = templates.apply(&cell, origin, action);
    }
    cell
}

#[test]
fn bounded_full_state_search_covers_projections_retries_and_cutoff() {
    let origin = Instant::now();
    let templates = FullTemplates::new();
    let initial = FullState {
        revision: 1,
        outbound: true,
        observed_at_s: 10,
        source_age_s: 10,
        stale: false,
    };

    let mut visited = BTreeMap::from([(initial, Vec::new())]);
    let mut queue = VecDeque::from([initial]);
    let mut transitions = 0usize;
    let mut outcomes = BTreeSet::new();

    while let Some(state) = queue.pop_front() {
        let trace = visited[&state].clone();
        let baseline_cell = replay_full_cell(&templates, origin, &trace);
        assert!(
            cell_matches_full_state(&baseline_cell, origin, state),
            "baseline mismatch after shortest trace {trace:?}"
        );

        for action in FULL_ACTIONS {
            transitions += 1;
            let cell = replay_full_cell(&templates, origin, &trace);
            let prior_at = origin + Duration::from_secs(state.observed_at_s);
            let prior_capture = cell.for_operation(prior_at);
            let prior_view = observe(&prior_capture);
            let actual_res = templates.apply(&cell, origin, action);
            let (expected_next, expected_res) = step_full_oracle(state, action);

            let mut next_trace = trace.clone();
            next_trace.push(action);
            assert_eq!(
                actual_res, expected_res,
                "result mismatch after {next_trace:?}"
            );
            if let Some(res) = actual_res {
                outcomes.insert(outcome_tag(res));
            }
            assert!(
                cell_matches_full_state(&cell, origin, expected_next),
                "post-state mismatch after {next_trace:?}"
            );
            let observed_prior = observe(&prior_capture);
            assert_eq!(
                observed_prior, prior_view,
                "prior capture mutated after {next_trace:?}"
            );

            if let Entry::Vacant(slot) = visited.entry(expected_next) {
                slot.insert(next_trace);
                queue.push_back(expected_next);
            }
        }
    }

    // Queue exhausted across all 12 reachable full states and all 7 installation outcomes.
    assert_eq!(visited.len(), 12);
    assert_eq!(transitions, 144);
    assert_eq!(outcomes.len(), 7);
}

#[test]
fn full_state_oracle_detects_stale_clearing_on_equal_age_retry() {
    let origin = Instant::now();
    let templates = FullTemplates::new();
    let trace = [
        FullAction::SameRevYoungerStaleObs20Auth5,
        FullAction::SameRevFreshTieAuth5,
    ];
    let expected = FullState {
        revision: 1,
        outbound: true,
        observed_at_s: 20,
        source_age_s: 15,
        stale: true,
    };

    let real_cell = replay_full_cell(&templates, origin, &trace);
    assert!(cell_matches_full_state(&real_cell, origin, expected));

    // Control fixture representing a defective equal-age fresh retry that clears stale
    // while keeping version, values, observed_at, and age identical.
    let faulty_cell = SnapshotCell::platform(CONSUMER_SCOPE);
    let mut fresh_retry = templates.rev1_on;
    fresh_retry.source_age_ms = 0;
    fresh_retry.stale = false;
    faulty_cell
        .install_projection(
            fresh_retry,
            origin + Duration::from_secs(20),
            Duration::from_secs(15),
        )
        .unwrap();
    assert!(!cell_matches_full_state(&faulty_cell, origin, expected));
}
