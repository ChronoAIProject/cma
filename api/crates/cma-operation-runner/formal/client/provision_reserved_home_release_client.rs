use cma_operation_runner::fenced_timeout::provision_reserved_home_release::{
    provision_reserved_home_release, ReservedHomeAction as Action,
    ReservedHomeObservation as Observation,
};
use cma_sandbox_contract::released_runtime::ReleasedRuntime;
use vstd::prelude::*;

verus! {

pub fn check_provision_reserved_home_release(
    release: &ReleasedRuntime, source: &u16, request: u32, home: u32, canary: &u8, error: i64,
)
    requires request != home,
{
    let bound = provision_reserved_home_release::<u32, u16, u8, i64, u64>(
        Observation::Start { has_home: true, request },
    );
    let first = provision_reserved_home_release::<u32, u16, u8, i64, u64>(
        Observation::Start { has_home: false, request },
    );
    let blocked = provision_reserved_home_release::<u32, u16, u8, i64, u64>(
        Observation::Placement(request, Err(error)),
    );
    let placed = provision_reserved_home_release::<u32, u16, u8, i64, u64>(
        Observation::Placement(request, Ok(())),
    );
    let failed = provision_reserved_home_release::<u32, u16, u8, i64, u64>(
        Observation::Reserved {
            home: Err(error), requires_current: true, canary: None,
            source: Some(source), release: Some(release),
        },
    );
    let live = provision_reserved_home_release::<u32, u16, u8, i64, u64>(
        Observation::Reserved {
            home: Ok(home), requires_current: true, canary: None,
            source: Some(source), release: Some(release),
        },
    );
    let bypass = provision_reserved_home_release::<u32, u16, u8, i64, u64>(
        Observation::Reserved {
            home: Ok(home), requires_current: true, canary: Some(canary),
            source: Some(source), release: Some(release),
        },
    );
    let accepted = provision_reserved_home_release::<u32, u16, u8, i64, u64>(
        Observation::Current { home, source, release, result: Ok(()) },
    );
    let stale = provision_reserved_home_release::<u32, u16, u8, i64, u64>(
        Observation::Current { home, source, release, result: Err(19) },
    );
    let ghost expected = bound is Keep && first == Action::CheckPlacement(request)
        && blocked == Action::Refuse(error) && placed == Action::Reserve(request)
        && failed == Action::Refuse(error) && live == Action::CheckCurrent(home, source, release)
        && bypass == Action::Save(home, None) && accepted == Action::Save(home, Some(release))
        && stale == Action::Refresh(source);
    assert(expected); // checks provision_reserved_home_release_result with provision_reserved_home_release_client::check_provision_reserved_home_release in provision_reserved_home_release::reserved_home_waits_for_the_original_release_or_refreshes
}

}
