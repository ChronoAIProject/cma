use cma_conversation_service::environment_release_rules::*;
use cma_conversation_service::environment_rules::*;


#[test]
fn mounted_home_requires_view_permission_before_active_state() {
    let forbidden = environment_home(false, false, Some(MountedHome::Available));
    let inactive = environment_home(true, false, Some(MountedHome::Available));
    let read = environment_home(true, true, None);
    let unsupported = environment_home(true, true, Some(MountedHome::Unsupported));
    assert!(forbidden == EnvironmentHome::Forbidden && inactive == EnvironmentHome::Inactive && read == EnvironmentHome::CheckMount && unsupported == EnvironmentHome::Record(MountedHome::Unsupported));
}

#[test]
fn background_probe_requires_all_three_original_facts() {
    let wanted = environment_background(true, true, true);
    let no_adapter = environment_background(false, true, true);
    let no_history = environment_background(true, false, true);
    let inactive = environment_background(true, true, false);
    assert!(wanted && !no_adapter && !no_history && !inactive);
}

#[test]
fn an_observed_entry_wins_and_only_the_winning_claim_uses_capacity() {
    let settled = environment_observation(true, Some(true), Some(true));
    let unclaimed = environment_observation(false, None, None);
    let lost = environment_observation(false, Some(false), Some(true));
    let capacity = environment_observation(false, Some(true), None);
    let release = environment_observation(false, Some(true), Some(false));
    let start = environment_observation(false, Some(true), Some(true));
    assert!(settled == CacheObservation::Retain && unclaimed == CacheObservation::Claim && lost == CacheObservation::Retain && capacity == CacheObservation::ReadCapacity && release == CacheObservation::Release && start == CacheObservation::Start);
}

#[test]
fn either_temporary_feature_requests_revalidation() {
    let browser = environment_retry(true, false);
    let control = environment_retry(false, true);
    let settled = environment_retry(false, false);
    assert!(browser && control && !settled);
}

#[test]
fn retry_delay_keeps_the_digest_byte_remainder() {
    let minimum = environment_retry_delay(0);
    let middle = environment_retry_delay(4);
    let maximum = environment_retry_delay(5);
    let last = environment_retry_delay(255);
    assert!(minimum == 2 && middle == 3 && maximum == 4 && last == 2);
}


#[test]
fn runtime_equality_includes_binding_time_and_optional_boot() {
    let original = EnvironmentRuntime {
        boot: Some("boot"),
        runtime: "runtime",
        version: "version",
        generation: Some(5),
        bound_at: "old",
    };
    let changed_time = EnvironmentRuntime { bound_at: "new", ..original };
    let missing_boot = EnvironmentRuntime { boot: None, ..original };
    assert!(environment_runtime_matches(Some(original), Some(original)));
    assert!(!environment_runtime_matches(Some(original), Some(changed_time)));
    assert!(!environment_runtime_matches(Some(original), Some(missing_boot)));
    assert!(!environment_runtime_matches(None, Some(original)));
}

#[test]
fn every_part_of_the_authorized_snapshot_remains_current() {
    let before = || EnvironmentReleaseValues {
        runtime: None,
        home: &17u64,
        status: 3,
        credential: &19u64,
        agent: Some(("a", "old")),
    };
    assert!(environment_release_matches(before(), before(), u64::eq, u64::eq));
    let changed_runtime = EnvironmentReleaseValues {
        runtime: Some(EnvironmentRuntime {
            boot: None, runtime: "a", version: "a", generation: None, bound_at: "old",
        }),
        ..before()
    };
    assert!(!environment_release_matches(before(), changed_runtime, |_, _| {
        panic!("changed runtime must not read home equality")
    }, |_, _| panic!("changed runtime must not read credential equality")));
    let changed_home = EnvironmentReleaseValues { home: &18u64, ..before() };
    assert!(!environment_release_matches(before(), changed_home, u64::eq, |_, _| {
        panic!("changed home must not read credential equality")
    }));
    let changed_status = EnvironmentReleaseValues { status: 4, ..before() };
    assert!(!environment_release_matches(before(), changed_status, u64::eq, |_, _| {
        panic!("changed state must not read credential equality")
    }));
    let changed_credential = EnvironmentReleaseValues { credential: &21u64, ..before() };
    assert!(!environment_release_matches(before(), changed_credential, u64::eq, u64::eq));
    let recreated = EnvironmentReleaseValues { agent: Some(("a", "new")), ..before() };
    assert!(!environment_release_matches(before(), recreated, u64::eq, u64::eq));
}

#[test]
fn writable_requires_the_original_available_home_and_permission() {
    let available = EnvironmentHome::Record(MountedHome::Available);
    assert_eq!(environment_writable(available, None), None);
    assert_eq!(environment_writable(available, Some(false)), Some(false));
    assert_eq!(environment_writable(available, Some(true)), Some(true));
    for home in [
        EnvironmentHome::Forbidden,
        EnvironmentHome::Inactive,
        EnvironmentHome::CheckMount,
        EnvironmentHome::Record(MountedHome::Unsupported),
        EnvironmentHome::Record(MountedHome::Unavailable),
    ] {
        assert_eq!(environment_writable(home, Some(true)), Some(false), "{home:?}");
        assert_eq!(environment_writable(home, None), Some(false), "{home:?}");
    }
}
