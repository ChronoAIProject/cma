use cma_types::pressure::pressure_proofs::*;
use vstd::prelude::*;

verus! {
spec fn episode<T>(opened_at: T, settling_since: Option<T>) -> Phase<T> {
    Phase::Open {
        opened_at, limit: 251, peak_permille: 833, peak: 97, below: 3, returning: 1, settling_since,
    }
}

// The callbacks have disjoint domains. Only the opening callback accepts 17.
pub fn check_mapping() {
    let opening = |n: u64| -> (r: u8)
        requires n == 17,
        ensures r == 5,
        { 5 };
    let settling = |n: u64| -> (r: u8)
        requires n == 29,
        ensures r == 9,
        { 9 };
    let full = Phase::Open {
        opened_at: 17u64, limit: 251, peak_permille: 833, peak: 97,
        below: 3, returning: 1, settling_since: Some(29u64),
    };
    let converted = full.map_times(opening, settling);
    assert(converted == episode(5u8, Some(9u8))); // checks pressure_times_mapped as timestamp_mapping with timestamp_client::check_mapping in checks::pressure::thresholds_gaps_peaks_and_settle
    let missing = Phase::Open {
        opened_at: 17u64, limit: 251, peak_permille: 833, peak: 97,
        below: 3, returning: 1, settling_since: None,
    };
    let converted = missing.map_times(opening, settling);
    assert(converted == episode(5u8, None));
    let quiet = Phase::<u64>::Quiet { above: 6 }.map_times(opening, settling);
    assert(quiet == Phase::<u8>::Quiet { above: 6 });
}

// No call to the mapping function supplies these facts.
pub fn mapping_literals() {
    let opening = |n: u64| -> (r: u8)
        requires n == 17,
        ensures r == 5,
        { 5 };
    let settling = |n: u64| -> (r: u8)
        requires n == 29,
        ensures r == 9,
        { 9 };
    let ghost quiet = Phase::<u64>::Quiet { above: 6 };
    let ghost full = episode(17u64, Some(29u64));
    let ghost missing = episode(17u64, None);
    assert(pressure_callbacks_ready(quiet, opening, settling));
    assert(pressure_callbacks_ready(missing, opening, settling));
    assert(pressure_callbacks_ready(full, opening, settling));
    assert(pressure_callbacks_ready(episode(29u64, Some(17u64)), opening, settling)
        == (opening.requires((29u64,)) && settling.requires((17u64,))));
    assert(pressure_callbacks_ready(episode(17u64, Some(17u64)), opening, settling)
        == settling.requires((17u64,)));
    assert(pressure_times_mapped(quiet, opening, settling, Phase::<u8>::Quiet { above: 6 }));
    assert(!pressure_times_mapped(quiet, opening, settling, Phase::<u8>::Quiet { above: 0 }));
    assert(pressure_times_mapped(full, opening, settling, episode(5u8, Some(9u8)))
        == (opening.ensures((17u64,), 5u8) && settling.ensures((29u64,), 9u8)));
    assert(!pressure_times_mapped(full, opening, settling, episode(5u8, None)));
    assert(pressure_times_mapped(missing, opening, settling, episode(5u8, None))
        == opening.ensures((17u64,), 5u8));
    assert(!pressure_times_mapped(missing, opening, settling, episode(5u8, Some(9u8))));
}

pub fn check_selection<T>(stamp: Stamp, previous: T, now: T) {
    let actual = select_timestamp(stamp, previous, now);
    assert(actual == (match stamp { Stamp::Now => now, Stamp::Keep => previous })); // checks pressure_stamp_selected as timestamp_selection with timestamp_client::check_selection in checks::pressure::timestamp_selection_and_return
}

// Start from the requested phase. Each slot can inherit only its own prior value.
spec fn expected_install<T>(prior: Phase<T>, plan: Phase<Stamp>, now: T) -> Phase<T> {
    match plan {
        Phase::Quiet { above } => Phase::Quiet { above },
        Phase::Open { opened_at, limit, peak_permille, peak, below, returning, settling_since } => {
            let start = match (prior, opened_at) {
                (Phase::Open { opened_at: saved, .. }, Stamp::Keep) => saved,
                _ => now,
            };
            let timer = match (prior, settling_since) {
                (_, None) => None,
                (Phase::Open { settling_since: Some(saved), .. }, Some(Stamp::Keep)) => Some(saved),
                _ => Some(now),
            };
            Phase::Open {
                opened_at: start, limit, peak_permille, peak, below, returning, settling_since: timer,
            }
        },
    }
}

pub fn check_install<T: Copy>(prior: Phase<T>, plan: Phase<Stamp>, now: T) {
    let actual = install_timestamps(prior, plan, now);
    assert(actual == expected_install(prior, plan, now)); // checks pressure_timestamps_installed as timestamp_install with timestamp_client::check_install in checks::pressure::thresholds_gaps_peaks_and_settle
}

pub proof fn installation_literals() {
    assert(pressure_stamp_selected(Stamp::Keep, 17u64, 41u64, 17u64));
    assert(!pressure_stamp_selected(Stamp::Keep, 17u64, 41u64, 41u64));
    assert(pressure_stamp_selected(Stamp::Now, 17u64, 41u64, 41u64));
    assert(!pressure_stamp_selected(Stamp::Now, 17u64, 41u64, 17u64));
    let prior = episode(17u64, Some(29u64));
    let quiet = Phase::<u64>::Quiet { above: 6 };
    let keep = episode(Stamp::Keep, Some(Stamp::Keep));
    let restart = episode(Stamp::Keep, Some(Stamp::Now));
    let clear = episode(Stamp::Keep, None);
    let first = episode(Stamp::Now, None);
    assert(pressure_timestamps_installed(quiet, first, 41, episode(41, None)));
    assert(pressure_timestamps_installed(quiet, keep, 41, episode(41, Some(41))));
    assert(pressure_timestamps_installed(prior, keep, 41, episode(17, Some(29))));
    assert(!pressure_timestamps_installed(prior, keep, 41, episode(29, Some(17))));
    assert(pressure_timestamps_installed(episode(17u64, None), keep, 41, episode(17, Some(41))));
    assert(pressure_timestamps_installed(prior, restart, 41, episode(17, Some(41))));
    assert(!pressure_timestamps_installed(prior, restart, 41, episode(17, Some(29))));
    assert(pressure_timestamps_installed(prior, clear, 41, episode(17, None)));
    assert(!pressure_timestamps_installed(prior, clear, 41, episode(17, Some(29))));
    assert(pressure_timestamps_installed(prior, episode(Stamp::Now, Some(Stamp::Keep)), 41,
        episode(41, Some(29))));
    assert(pressure_timestamps_installed(prior, Phase::Quiet { above: 6 }, 41, quiet));
    assert(!pressure_timestamps_installed(prior, Phase::Quiet { above: 6 }, 41,
        Phase::Quiet { above: 0 }));
}

pub fn check_monitor_update() {
    let quiet = Phase::<u64>::Quiet { above: 0 };
    let cpu_plan = Phase::Open {
        opened_at: Stamp::Now, limit: 251, peak_permille: 833, peak: 97,
        below: 3, returning: 1, settling_since: None,
    };
    let memory_plan = Phase::Open {
        opened_at: Stamp::Now, limit: 251, peak_permille: 833, peak: 97,
        below: 3, returning: 1, settling_since: Some(Stamp::Now),
    };
    let cpu_edge = EpisodeTransition::Opened { used: 190, limit: 200, occupancy_permille: 950 };
    let memory_edge = EpisodeTransition::Opened { used: 900, limit: 1000, occupancy_permille: 900 };
    let result = install_pair((quiet, 17u64), (quiet, 41u64), ((cpu_plan, Some(cpu_edge)), (memory_plan, Some(memory_edge))));
    assert(result.cpu_phase == episode(17u64, None) && result.memory_phase == episode(41u64, Some(41u64))); // checks monitor_update with timestamp_client::check_monitor_update in checks::pressure::monitor_tracks_both_resources_independently
    assert(result.cpu_edge == Some(cma_types::CpuPressureTransition::Opened { used_millis: 190, limit_millis: 200, occupancy_permille: 950 }));
    assert(result.memory_edge == Some(cma_types::PressureTransition::Opened { used_bytes: 900, limit_bytes: 1000, occupancy_permille: 900 }));
}

}
