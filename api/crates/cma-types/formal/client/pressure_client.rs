use cma_types::pressure::pressure_proofs::*;
use cma_types::pressure::{CpuPressureTransition as Cpu, PressureTransition as Memory};
use cma_types::pressure::{settings, MemoryPressurePolicy as Policy};
use vstd::prelude::*;

verus! {
// Independent expected values. Compare the *previous* counts to the
// number of samples still needed. Increment only counters that survive.
spec fn increment(n: u16) -> u16 {
    if n == 65535 { n } else { (n + 1) as u16 }
}

spec fn end(used: u64, limit: u64, perm: u16, age: u64) -> Output {
    (Phase::Quiet { above: 0 }, Some(EpisodeTransition::Closed {
        peak: used, limit, peak_permille: perm, duration_seconds: (age % 4294967296) as u32,
    }))
}

spec fn teardown(s: Phase<u64>) -> Output {
    match s {
        Phase::Quiet { .. } => (Phase::Quiet { above: 0 }, None),
        Phase::Open { peak, limit, peak_permille, opened_at, .. } =>
            end(peak, limit, peak_permille, opened_at),
    }
}

spec fn expected(input: Input) -> Output {
    match input {
        Input::Stop(s) => teardown(s),
        Input::Read(s, x, policy) => {
            let (high, low, enter, exit, floor) = settings(policy);
            let complete = x.occupancy_permille.is_some() && x.limit.is_some();
            let level = x.occupancy_permille->Some_0;
            let limit = x.limit->Some_0;
            match s {
                Phase::Quiet { above } => {
                    if complete && level >= high && above >= enter - 1 {
                        (Phase::Open {
                            opened_at: Stamp::Now, limit, peak: x.used, peak_permille: level,
                            below: 0, returning: 0, settling_since: None,
                        }, Some(EpisodeTransition::Opened {
                            used: x.used, limit, occupancy_permille: level,
                        }))
                    } else {
                        let count = if !complete { above } else if level < high { 0u16 }
                            else { increment(above) };
                        (Phase::Quiet { above: count }, None)
                    }
                },
                Phase::Open { opened_at, limit: original, peak, peak_permille, below, returning, settling_since } => {
                    let pending = settling_since.is_some();
                    let old_timer = if pending { Some(Stamp::Keep) } else { None };
                    let raised = if complete && x.used > peak { x.used } else { peak };
                    let height = if complete && level > peak_permille { level } else { peak_permille };
                    let high_return = pending && level >= high;
                    let cancels = high_return && returning >= enter - 1;
                    if complete && pending && settling_since->Some_0 >= floor && !cancels {
                        end(raised, original, height, opened_at)
                    } else {
                        let timer = if !complete { old_timer }
                            else if cancels { None }
                            else if !pending && level < low && below >= exit - 1 { Some(Stamp::Now) }
                            else { old_timer };
                        (Phase::Open {
                            opened_at: Stamp::Keep, limit: original, peak: raised, peak_permille: height,
                            below: if !complete { below } else if level < low { increment(below) } else { 0u16 },
                            returning: if !complete { returning }
                                else if high_return && !cancels { increment(returning) } else { 0u16 },
                            settling_since: timer,
                        }, None)
                    }
                },
            }
        },
    }
}

pub open spec fn legal(input: Input) -> bool {
    match input {
        Input::Stop(_) => true,
        Input::Read(_, _, p) => {
            let (h, l, n, m, t) = settings(p);
            1 <= h <= 1000 && h - l >= 50 && n > 1 && m >= n && t >= 60
        },
    }
}

// Induction on the CPU fold. Elapsed time conversion can change the
// clock fields but preserves the amount and limit.
spec fn fits<T>(s: Phase<T>) -> bool {
    match s {
        Phase::Quiet { .. } => true,
        Phase::Open { peak, limit, .. } => peak <= 4294967295 && limit <= 4294967295,
    }
}

spec fn cpu_input(input: Input) -> bool {
    match input {
        Input::Stop(s) => fits(s),
        Input::Read(s, x, _) => fits(s) && x.used <= 4294967295
            && (x.limit.is_some() ==> x.limit->Some_0 <= 4294967295),
    }
}

spec fn cpu_output(output: Output) -> bool {
    &&& fits(output.0)
    &&& match output.1 {
        None => true,
        Some(EpisodeTransition::Opened { used, limit, .. }) =>
            used <= 4294967295 && limit <= 4294967295,
        Some(EpisodeTransition::Closed { peak, limit, .. }) =>
            peak <= 4294967295 && limit <= 4294967295,
    }
}

pub fn check_step(input: Input)
    requires legal(input),
{
    let r = step(input);
    assert(r == expected(input)); // checks stepped as pressure_step with pressure_client::check_step in checks::pressure::thresholds_gaps_peaks_and_settle
    assert(fits(Phase::<u64>::Quiet { above: 0 }));
    assert(cpu_input(input) ==> cpu_output(r));
}

pub fn check_stop(state: Phase<u64>) {
    let r = stop(state);
    assert(r == teardown(state)); // checks stopped as pressure_stop with pressure_client::check_stop in checks::pressure::maximum_dwell_and_abandon
    assert(fits(state) ==> cpu_output(r));
}

pub fn check_pair(processor: Input, bytes: Input)
    requires legal(processor), legal(bytes),
{
    let (a, b) = pair(processor, bytes);
    assert(a == expected(processor)); // checks paired as pressure_pair with pressure_client::check_pair in checks::pressure::monitor_tracks_both_resources_independently
    assert(b == expected(bytes));
    assert(cpu_input(processor) ==> cpu_output(a));
}

pub fn check_memory(edge: Option<EpisodeTransition>) {
    let r = memory(edge);
    assert(match r { // checks memory_edge as pressure_memory with pressure_client::check_memory in checks::transitions::independent_peak_units_and_missing_cpu_samples
        None => edge.is_none(),
        Some(Memory::Opened { used_bytes, limit_bytes, occupancy_permille }) =>
            edge == Some(EpisodeTransition::Opened {
                used: used_bytes, limit: limit_bytes, occupancy_permille,
            }),
        Some(Memory::Closed { peak_bytes, limit_bytes, peak_permille, duration_seconds }) =>
            edge == Some(EpisodeTransition::Closed {
                peak: peak_bytes, limit: limit_bytes, peak_permille, duration_seconds,
            }),
    });
}

pub fn check_cpu(edge: Option<EpisodeTransition>) {
    let r = cpu(edge);
    assert(match edge { // checks processor_edge as pressure_cpu with pressure_client::check_cpu in checks::transitions::independent_peak_units_and_missing_cpu_samples
        None => r.is_none(),
        Some(EpisodeTransition::Opened { used, limit, occupancy_permille }) =>
            r == Some(Cpu::Opened {
                used_millis: used as u32, limit_millis: limit as u32, occupancy_permille,
            }),
        Some(EpisodeTransition::Closed { peak, limit, peak_permille, duration_seconds }) =>
            r == Some(Cpu::Closed {
                peak_millis: peak as u32, limit_millis: limit as u32, peak_permille, duration_seconds,
            }),
    });
    assert(cpu_output((Phase::Quiet { above: 0 }, edge)) ==> match r {
        None => edge.is_none(),
        Some(Cpu::Opened { used_millis, limit_millis, occupancy_permille }) =>
            edge == Some(EpisodeTransition::Opened {
                used: used_millis as u64, limit: limit_millis as u64, occupancy_permille,
            }),
        Some(Cpu::Closed { peak_millis, limit_millis, peak_permille, duration_seconds }) =>
            edge == Some(EpisodeTransition::Closed {
                peak: peak_millis as u64, limit: limit_millis as u64, peak_permille, duration_seconds,
            }),
    });
}
}

verus! {
// Establish both directions for arbitrary candidate results without using
// any postcondition. This also checks that the rule always has a solution.
pub proof fn step_is_exact(input: Input, r: Output) {
    assert(valid(input) == legal(input));
    if legal(input) {
        assert(stepped(input, r) == (r == expected(input)));
        assert(stepped(input, expected(input)));
    }
}

pub proof fn stop_is_exact(state: Phase<u64>, r: Output) {
    assert(stopped(state, r) == (r == teardown(state)));
    assert(stopped(state, teardown(state)));
}

pub proof fn pair_is_exact(a: Input, b: Input, r: (Output, Output))
    requires legal(a), legal(b),
{
    assert(paired(a, b, r) == (r == (expected(a), expected(b))));
    assert(paired(a, b, (expected(a), expected(b))));
}

pub proof fn projections_are_exact(
    edge: Option<EpisodeTransition>, m: Option<Memory>, c: Option<Cpu>,
) {
    let (bytes, millis) = match edge {
        None => (None, None),
        Some(EpisodeTransition::Opened { used, limit, occupancy_permille }) => (
            Some(Memory::Opened { used_bytes: used, limit_bytes: limit, occupancy_permille }),
            Some(Cpu::Opened {
                used_millis: used as u32, limit_millis: limit as u32, occupancy_permille,
            }),
        ),
        Some(EpisodeTransition::Closed { peak, limit, peak_permille, duration_seconds }) => (
            Some(Memory::Closed { peak_bytes: peak, limit_bytes: limit, peak_permille, duration_seconds }),
            Some(Cpu::Closed {
                peak_millis: peak as u32, limit_millis: limit as u32, peak_permille, duration_seconds,
            }),
        ),
    };
    assert(memory_edge(edge, m) == (m == bytes));
    assert(processor_edge(edge, c) == (c == millis));
    assert(memory_edge(edge, bytes));
    assert(processor_edge(edge, millis));
}

// These checks use only the predicates. No executable call can supply an
// answer. The five settings are the literal values accepted by the constructor.
spec fn reading(s: Phase<u64>, level: u16, p: Policy) -> Input {
    Input::Read(s, Reading { occupancy_permille: Some(level), used: 83, limit: Some(111) }, p)
}

spec fn live<T>(opened_at: T, below: u16, returning: u16, settling_since: Option<T>) -> Phase<T> {
    Phase::Open { opened_at, limit: 100, peak: 90, peak_permille: 910, below, returning, settling_since }
}

pub proof fn entry_boundaries(p: Policy)
    requires settings(p) == (800u16, 700u16, 2u16, 3u16, 60u32),
{
    let empty = Phase::<u64>::Quiet { above: 0 };
    let one = Phase::<u64>::Quiet { above: 1 };
    let opened = (Phase::Open {
        opened_at: Stamp::Now, limit: 111, peak: 83, peak_permille: 800,
        below: 0, returning: 0, settling_since: None,
    }, Some(EpisodeTransition::Opened { used: 83, limit: 111, occupancy_permille: 800 }));
    assert(valid(reading(empty, 800, p)));
    assert(stepped(reading(empty, 800, p), (Phase::Quiet { above: 1 }, None)));
    assert(!stepped(reading(empty, 800, p), opened));
    assert(stepped(reading(one, 799, p), (Phase::Quiet { above: 0 }, None)));
    assert(!stepped(reading(one, 799, p), opened));
    assert(stepped(reading(one, 800, p), opened));
    assert(!stepped(reading(one, 800, p), (Phase::Quiet { above: 2 }, None)));
    let gap = Input::Read(one, Reading { occupancy_permille: Some(999), used: 101, limit: None }, p);
    assert(stepped(gap, (Phase::Quiet { above: 1 }, None)));
    assert(!stepped(gap, opened));
    assert(streak(65534, true) == 65535);
    assert(streak(65535, true) == 65535);
    assert(streak(65535, false) == 0);
}

pub proof fn exit_boundaries(p: Policy)
    requires settings(p) == (800u16, 700u16, 2u16, 3u16, 60u32),
{
    let first = reading(live(4, 0, 0, None), 699, p);
    let second = reading(live(5, 1, 0, None), 699, p);
    let third = reading(live(6, 2, 0, None), 699, p);
    let started = (live(Stamp::Keep, 3, 0, Some(Stamp::Now)), None);
    assert(stepped(first, (live(Stamp::Keep, 1, 0, None), None)));
    assert(stepped(second, (live(Stamp::Keep, 2, 0, None), None)));
    assert(!stepped(second, started));
    assert(stepped(third, started));
    assert(!stepped(third, (live(Stamp::Keep, 3, 0, None), None)));
    let equal = reading(live(6, 2, 0, None), 700, p);
    assert(stepped(equal, (live(Stamp::Keep, 0, 0, None), None)));
    assert(!stepped(equal, started));
    let full = reading(live(7, 65535, 0, Some(1)), 0, p);
    assert(stepped(full, (live(Stamp::Keep, 65535, 0, Some(Stamp::Keep)), None)));
}

pub proof fn deadline_boundaries(p: Policy)
    requires settings(p) == (800u16, 700u16, 2u16, 3u16, 60u32),
{
    let old = live(100u64, 0, 1, Some(60u64));
    let closed = (Phase::Quiet { above: 0 }, Some(EpisodeTransition::Closed {
        peak: 90, limit: 100, peak_permille: 910, duration_seconds: 100,
    }));
    let cancelled = (live(Stamp::Keep, 0, 0, None), None);
    let first = reading(live(99, 0, 0, Some(59)), 800, p);
    assert(stepped(first, (live(Stamp::Keep, 0, 1, Some(Stamp::Keep)), None)));
    assert(!stepped(first, cancelled));
    assert(!stepped(first, closed));
    assert(stepped(reading(live(100, 0, 0, Some(60)), 800, p), closed));
    assert(stepped(reading(old, 799, p), closed));
    assert(!stepped(reading(old, 799, p), cancelled));
    assert(stepped(reading(old, 800, p), cancelled));
    assert(!stepped(reading(old, 800, p), closed));
    let missing = Input::Read(old, Reading { occupancy_permille: None, used: 150, limit: Some(9) }, p);
    assert(stepped(missing, (live(Stamp::Keep, 0, 1, Some(Stamp::Keep)), None)));
    assert(!stepped(missing, closed));
    let last = Input::Read(live(4294967296, 0, 0, Some(60)),
        Reading { occupancy_permille: Some(920), used: 120, limit: Some(0) }, p);
    assert(stepped(last, (Phase::Quiet { above: 0 }, Some(EpisodeTransition::Closed {
        peak: 120, limit: 100, peak_permille: 920, duration_seconds: 0,
    }))));
}

pub proof fn teardown_and_pair_boundaries() {
    let one = Phase::<u64>::Quiet { above: 1 };
    let reset = (Phase::Quiet { above: 0 }, None);
    let last = live(4294967295u64, 0, 0, None);
    let wrap = live(4294967296u64, 0, 1, Some(2u64));
    let max = (Phase::Quiet { above: 0 }, Some(EpisodeTransition::Closed {
        peak: 90, limit: 100, peak_permille: 910, duration_seconds: 4294967295,
    }));
    let zero = (Phase::Quiet { above: 0 }, Some(EpisodeTransition::Closed {
        peak: 90, limit: 100, peak_permille: 910, duration_seconds: 0,
    }));
    assert(stopped(one, reset));
    assert(!stopped(one, zero));
    assert(stopped(last, max));
    assert(stopped(wrap, zero));
    assert(!stopped(wrap, max));
    assert(!stopped(wrap, reset));
    assert(paired(Input::Stop(last), Input::Stop(wrap), (max, zero)));
    assert(!paired(Input::Stop(last), Input::Stop(wrap), (zero, max)));
    assert(paired(Input::Stop(one), Input::Stop(wrap), (reset, zero)));
    assert(!paired(Input::Stop(one), Input::Stop(wrap), (reset, reset)));
}

pub proof fn projection_boundaries() {
    assert(4294967296u64 as u32 == 0u32) by(bit_vector);
    let opened = Some(EpisodeTransition::Opened {
        used: 4294967295, limit: 4294967296, occupancy_permille: 900,
    });
    let closed = Some(EpisodeTransition::Closed {
        peak: 4294967296, limit: 4294967295, peak_permille: 910, duration_seconds: 7,
    });
    let bytes = Some(Memory::Opened {
        used_bytes: 4294967295, limit_bytes: 4294967296, occupancy_permille: 900,
    });
    let peak = Some(Memory::Closed {
        peak_bytes: 4294967296, limit_bytes: 4294967295, peak_permille: 910, duration_seconds: 7,
    });
    assert(memory_edge(None, None));
    assert(memory_edge(opened, bytes));
    assert(memory_edge(closed, peak));
    assert(!memory_edge(closed, bytes));
    assert(!memory_edge(opened, None));
    assert(processor_edge(None, None));
    assert(processor_edge(opened, Some(Cpu::Opened {
        used_millis: 4294967295, limit_millis: 0, occupancy_permille: 900,
    })));
    assert(processor_edge(closed, Some(Cpu::Closed {
        peak_millis: 0, limit_millis: 4294967295, peak_permille: 910, duration_seconds: 7,
    })));
    assert(!processor_edge(closed, None));
}
}
