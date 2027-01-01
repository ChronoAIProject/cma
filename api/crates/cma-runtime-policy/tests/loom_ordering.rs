use std::sync::{
    atomic::{AtomicBool, AtomicU8, Ordering},
    Arc as StdArc,
};
use std::time::{Duration, Instant};

use loom::{
    model::Builder,
    sync::{Arc, Mutex},
    thread,
};
use uuid::Uuid;

// The production modules resolve crate::Mutex to Loom's mutex. The loaded
// snapshots still use std::sync::Arc, including copy-on-write for stale marks.
#[path = "../src/authority.rs"]
mod authority;
#[path = "../src/digest.rs"]
mod digest;

#[path = "../src/registry.rs"]
mod registry;
#[path = "../src/rules.rs"]
mod rules;
#[path = "../src/snapshot.rs"]
mod snapshot;
#[path = "../src/state.rs"]
mod state;

pub use registry::{
    ContractError, FailurePolicy, RegistryV1, RuntimeSwitchKey, Scope, SwitchSpec, SwitchValues,
};
pub use snapshot::{Freshness, Projection, Revision, SnapshotVersion, ValidatedSnapshot};
pub use state::{InstallResult, OperationPolicy, RuntimePolicyReader, SnapshotCell, SourceMode};

const AUTHORITY_SCOPE: Scope = RuntimeSwitchKey::SandboxDetailTimings.spec().owner;

type PolicyView = (i64, Duration, Freshness, bool);

fn snapshot(revision: i64, outbound: bool) -> ValidatedSnapshot {
    let mut values = RegistryV1::defaults(AUTHORITY_SCOPE);
    values.insert(RuntimeSwitchKey::OutboundMessages, outbound);
    let version = SnapshotVersion::v1(Uuid::from_u128(1), Revision::new(revision).unwrap());
    ValidatedSnapshot::from_effective(version, AUTHORITY_SCOPE, values).unwrap()
}

fn view(policy: &OperationPolicy) -> PolicyView {
    let version = policy.version().unwrap();
    let revision = version.revision.get();
    let outbound = policy.allows_new_outbound();
    let expected = snapshot(revision, outbound);
    assert_eq!(policy.source(), SourceMode::Platform);
    assert_eq!(version, expected.version());
    assert_eq!(policy.values(), expected.values());
    (
        revision,
        policy.source_age().unwrap(),
        policy.freshness(),
        outbound,
    )
}

fn capture_bit(captured: PolicyView, allowed: &[PolicyView]) -> u8 {
    let index = allowed
        .iter()
        .position(|candidate| *candidate == captured)
        .unwrap_or_else(|| panic!("unexpected capture {captured:?}, expected one of {allowed:?}"));
    1 << index
}

fn schedules() -> Builder {
    let mut model = Builder::new();
    model.max_threads = 3;
    model.max_branches = 100;
    model.preemption_bound = Some(2);
    // Each scenario needs its own schedule search to collect its witnesses.
    model.checkpoint_file = None;
    assert!(
        model.max_permutations.is_none() && model.max_duration.is_none(),
        "unset LOOM_MAX_PERMUTATIONS and LOOM_MAX_DURATION for complete bounded exploration"
    );
    assert_ne!(
        model.checkpoint_interval, 0,
        "LOOM_CHECKPOINT_INTERVAL must be positive"
    );
    model
}

#[test]
fn a_late_failure_and_a_reader_can_race_a_same_revision_refresh() {
    let start = Instant::now();
    let one_second = Duration::from_secs(1);
    let refreshed = start + Duration::from_secs(2);
    let authority = refreshed - one_second;
    for (read_started, age) in [
        (authority, Duration::ZERO),
        (authority - Duration::from_nanos(1), one_second),
        (authority, one_second),
    ] {
        let baseline = (1, Duration::from_secs(2), Freshness::Fresh, true);
        let marked = (1, Duration::from_secs(2), Freshness::Stale, true);
        let fresh = (1, age, Freshness::Fresh, true);
        let stale = (1, age, Freshness::Stale, true);
        let tied = read_started == refreshed - age;
        let observations = StdArc::new(AtomicU8::new(0));
        let seen = observations.clone();

        schedules().check(move || {
            let cell = Arc::new(SnapshotCell::platform(AUTHORITY_SCOPE));
            cell.install(snapshot(1, true), start, Duration::ZERO)
                .unwrap();
            let before = cell.for_operation(refreshed);

            let writer = cell.clone();
            let refresh = thread::spawn(move || writer.install(snapshot(1, true), refreshed, age));
            let reporter = cell.clone();
            let fail = thread::spawn(move || reporter.mark_stale_since(read_started));

            let during = cell.for_operation(refreshed);
            assert_eq!(refresh.join().unwrap(), Ok(InstallResult::Refreshed));
            fail.join().unwrap();

            assert_eq!(view(&before), baseline);
            let captured = view(&during);
            let final_view = view(&cell.for_operation(refreshed));
            let bit = if final_view == fresh {
                capture_bit(captured, &[baseline, marked, fresh])
            } else {
                // Only a tied failure after refresh can mark the new observation.
                assert!(tied);
                assert_eq!(final_view, stale);
                capture_bit(captured, &[baseline, fresh, stale]) << 3
            };
            seen.fetch_or(bit, Ordering::Relaxed);
        });
        assert_eq!(
            observations.load(Ordering::Relaxed),
            if tied { 0b11_1111 } else { 0b00_0111 },
            "every legal retained capture must occur for this failure timestamp"
        );
    }
}

#[test]
fn competing_revisions_publish_coherent_captures() {
    let now = Instant::now();
    let baseline = (1, Duration::from_secs(2), Freshness::Fresh, true);
    let accepted_lower = (2, Duration::from_secs(6), Freshness::Fresh, false);
    let winner = (3, Duration::from_secs(1), Freshness::Fresh, true);
    let observations = StdArc::new(AtomicU8::new(0));
    let seen = observations.clone();

    schedules().check(move || {
        let cell = Arc::new(SnapshotCell::platform(AUTHORITY_SCOPE));
        cell.install(snapshot(1, true), now, Duration::from_secs(2))
            .unwrap();
        let before = cell.for_operation(now);

        let lower = cell.clone();
        let install_lower =
            thread::spawn(move || lower.install(snapshot(2, false), now, Duration::from_secs(6)));
        let higher = cell.clone();
        let install_higher =
            thread::spawn(move || higher.install(snapshot(3, true), now, Duration::from_secs(1)));

        let during = cell.for_operation(now);
        assert_eq!(install_higher.join().unwrap(), Ok(InstallResult::Installed));
        let captured = view(&during);
        let bit = match install_lower.join().unwrap() {
            Ok(InstallResult::Installed) => {
                capture_bit(captured, &[baseline, accepted_lower, winner])
            }
            Err(ContractError::OlderRevision) => capture_bit(captured, &[baseline, winner]) << 3,
            result => panic!("unexpected lower revision result {result:?}"),
        };

        assert_eq!(view(&before), baseline);
        assert_eq!(view(&cell.for_operation(now)), winner);
        seen.fetch_or(bit, Ordering::Relaxed);
    });
    assert_eq!(
        observations.load(Ordering::Relaxed),
        0b1_1111,
        "both revision orders must reach every legal retained capture"
    );

    competing_observations_of_one_revision(now);
}

fn competing_observations_of_one_revision(start: Instant) {
    let earlier = start + Duration::from_secs(2);
    let later = start + Duration::from_secs(3);
    let later_age = Duration::from_nanos(1);
    let baseline = (1, Duration::from_secs(3), Freshness::Fresh, true);
    let intermediate = (1, Duration::from_secs(1), Freshness::Fresh, true);
    let winner = (1, later_age, Freshness::Fresh, true);
    let observations = StdArc::new(AtomicU8::new(0));
    let seen = observations.clone();

    schedules().check(move || {
        let cell = Arc::new(SnapshotCell::platform(AUTHORITY_SCOPE));
        cell.install(snapshot(1, true), start, Duration::ZERO)
            .unwrap();
        let before = cell.for_operation(later);

        let first = cell.clone();
        let older =
            thread::spawn(move || first.install(snapshot(1, true), earlier, Duration::ZERO));
        let second = cell.clone();
        let newer = thread::spawn(move || second.install(snapshot(1, true), later, later_age));

        let during = cell.for_operation(later);
        assert_eq!(newer.join().unwrap(), Ok(InstallResult::Refreshed));
        let captured = view(&during);
        let bit = match older.join().unwrap() {
            Ok(InstallResult::Refreshed) => {
                capture_bit(captured, &[baseline, intermediate, winner])
            }
            Ok(InstallResult::Unchanged) => {
                // The earlier observation regresses even though its raw age is zero.
                capture_bit(captured, &[baseline, winner]) << 3
            }
            result => panic!("unexpected earlier observation result {result:?}"),
        };
        assert_eq!(view(&before), baseline);
        assert_eq!(view(&cell.for_operation(later)), winner);
        seen.fetch_or(bit, Ordering::Relaxed);
    });
    assert_eq!(
        observations.load(Ordering::Relaxed),
        0b1_1111,
        "both same-revision orders must reach every legal retained capture"
    );
}

#[test]
fn competing_observation_time_and_authority_age_admit_either_winner() {
    let start = Instant::now();
    let initial_at = start + Duration::from_secs(5);
    let earlier_at = start + Duration::from_secs(8);
    let later_at = start + Duration::from_secs(10);
    let baseline = (1, Duration::from_secs(10), Freshness::Fresh, true);
    let earlier_winner = (1, Duration::from_secs(4), Freshness::Fresh, true);
    let later_winner = (1, Duration::from_secs(9), Freshness::Fresh, true);
    // Record the baseline and published captures for each winner across schedules.
    let observations = StdArc::new(AtomicU8::new(0));
    let seen = observations.clone();

    schedules().check(move || {
        let cell = Arc::new(SnapshotCell::platform(AUTHORITY_SCOPE));
        cell.install(snapshot(1, true), initial_at, Duration::from_secs(5))
            .unwrap();
        let before = cell.for_operation(later_at);

        // The earlier observation carries younger authority (t=6s versus t=1s).
        let earlier = cell.clone();
        let earlier_install = thread::spawn(move || {
            earlier.install(snapshot(1, true), earlier_at, Duration::from_secs(2))
        });
        let later = cell.clone();
        let later_install = thread::spawn(move || {
            later.install(snapshot(1, true), later_at, Duration::from_secs(9))
        });

        let during = cell.for_operation(later_at);
        let results = (
            earlier_install.join().unwrap(),
            later_install.join().unwrap(),
        );
        let (winner, baseline_bit) = match results {
            (Ok(InstallResult::Refreshed), Ok(InstallResult::Unchanged)) => {
                (earlier_winner, 0b0001)
            }
            (Ok(InstallResult::Unchanged), Ok(InstallResult::Refreshed)) => (later_winner, 0b0100),
            other => panic!("unexpected observation race results {other:?}"),
        };
        let captured = view(&during);
        let observation = if captured == baseline {
            baseline_bit
        } else {
            assert_eq!(captured, winner);
            baseline_bit << 1
        };
        assert_eq!(view(&before), baseline);
        assert_eq!(view(&cell.for_operation(later_at)), winner);
        seen.fetch_or(observation, Ordering::Relaxed);
    });
    assert_eq!(
        observations.load(Ordering::Relaxed),
        0b1111,
        "each write order must capture both the baseline and the published winner"
    );
}

#[test]
fn detects_a_stale_write_after_an_unfenced_comparison() {
    fn install_unfenced(revision: &Mutex<i64>, proposed: i64) -> bool {
        let observed = *revision.lock().unwrap();
        let fresh = || rules::Observation {
            age: 0,
            stale: false,
        };
        // Both proposals share an epoch and differ from every revision they can read.
        let installed = snapshot(observed, false);
        let offered = snapshot(proposed, true);
        let decision = rules::compare_installation(
            &installed.installation_view(),
            &offered.installation_view(),
            0,
            0,
            fresh(),
            fresh(),
        );
        if observed >= proposed {
            assert!(matches!(
                decision,
                Err(rules::RevisionRefusal::OlderRevision)
            ));
            return false;
        }
        assert!(matches!(decision, Ok(InstallResult::Installed)));
        // The other writer can publish after this comparison.
        *revision.lock().unwrap() = proposed;
        true
    }

    // Record a witness across executions without synchronizing the two writers.
    let saw_lost_update = StdArc::new(AtomicBool::new(false));
    let saw_lost_update_in_model = StdArc::clone(&saw_lost_update);
    schedules().check(move || {
        let revision = Arc::new(Mutex::new(0));
        let lower = revision.clone();
        let higher = revision.clone();
        let install_lower = thread::spawn(move || install_unfenced(&lower, 1));
        let install_higher = thread::spawn(move || install_unfenced(&higher, 2));
        let lower_accepted = install_lower.join().unwrap();
        let higher_accepted = install_higher.join().unwrap();
        let stored = *revision.lock().unwrap();
        if (lower_accepted, higher_accepted, stored) == (true, true, 1) {
            saw_lost_update_in_model.store(true, Ordering::Relaxed);
        }
    });
    assert!(
        saw_lost_update.load(Ordering::Relaxed),
        "expected both writes to succeed and the lower revision to remain"
    );
}
