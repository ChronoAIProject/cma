use super::settings;
use vstd::prelude::*;

verus! {
// A quiet phase needs neither conversion. An absent settling time places
// no requirement on the second callback.
#[verifier::prophetic]
pub open spec fn pressure_callbacks_ready<T, U, F: FnOnce(T) -> U, G: FnOnce(T) -> U>(
    phase: Phase<T>, opened: F, since: G,
) -> bool {
    match phase {
        Phase::Quiet { .. } => true,
        Phase::Open { opened_at, settling_since, .. } =>
            opened.requires((opened_at,))
                && (settling_since.is_some() ==> since.requires((settling_since->Some_0,))),
    }
}

#[verifier::prophetic]
pub open spec fn pressure_times_mapped<T, U, F: FnOnce(T) -> U, G: FnOnce(T) -> U>(
    phase: Phase<T>, opened: F, since: G, result: Phase<U>,
) -> bool {
    match phase {
        Phase::Quiet { above } => result == Phase::Quiet { above },
        Phase::Open { opened_at, limit, peak_permille, peak, below, returning, settling_since } =>
            if let Phase::Open {
                opened_at: start, limit: cap, peak_permille: height, peak: amount,
                below: exit, returning: entry, settling_since: timer,
            } = result {
                &&& (cap, height, amount, exit, entry) == (limit, peak_permille, peak, below, returning)
                &&& opened.ensures((opened_at,), start)
                &&& match settling_since {
                    None => timer.is_none(),
                    Some(t) => timer.is_some() && since.ensures((t,), timer->Some_0),
                }
            } else {
                false
            },
    }
}

// The constructor and wire decoder enforce these constraints. A caller may
// supply a different valid policy on every reading.
pub open spec fn valid(input: Input) -> bool {
    match input {
        Input::Stop(_) => true,
        Input::Read(_, _, p) => {
            let (high, low, enter, exit, dwell) = settings(p);
            low + 50 <= high <= 1000 && 2 <= enter <= exit && dwell >= 60
        },
    }
}

pub open spec fn streak(n: u16, qualifies: bool) -> int {
    if !qualifies { 0 } else if n < 65535 { n + 1 } else { 65535 }
}

// Both ways of closing retain the opening limit and the low 32 bits of
// the whole elapsed seconds. Neither retains an entry streak or a timer.
pub open spec fn closed(peak: u64, limit: u64, perm: u16, age: u64, r: Output) -> bool {
    &&& r.0 == (Phase::Quiet { above: 0 })
    &&& match r.1 {
        Some(EpisodeTransition::Closed { peak: amount, limit: original, peak_permille, duration_seconds }) =>
            amount == peak && original == limit && peak_permille == perm
                && duration_seconds == age % 4294967296,
        _ => false,
    }
}

pub open spec fn stopped(state: Phase<u64>, r: Output) -> bool {
    match state {
        Phase::Quiet { .. } => r == (Phase::Quiet { above: 0 }, None),
        Phase::Open { opened_at, peak, limit, peak_permille, .. } =>
            closed(peak, limit, peak_permille, opened_at, r),
    }
}

// A missing field freezes even a partial streak or an expired timer.
pub open spec fn unchanged(state: Phase<u64>, r: Output) -> bool {
    &&& r.1.is_none()
    &&& r.0 == match state {
        Phase::Quiet { above } => Phase::Quiet { above },
        Phase::Open { limit, peak, peak_permille, below, returning, settling_since, .. } =>
            Phase::Open {
                opened_at: Stamp::Keep, limit, peak, peak_permille, below, returning,
                settling_since: if settling_since.is_some() { Some(Stamp::Keep) } else { None },
            },
    }
}

// Equality enters the high band. Only a strict crossing below the low
// threshold counts toward exit. The return streak wins a tie with the floor.
pub open spec fn stepped(input: Input, r: Output) -> bool {
    match input {
        Input::Stop(s) => stopped(s, r),
        Input::Read(s, x, p) => {
            let (high, low, enter, exit, dwell) = settings(p);
            if x.occupancy_permille.is_none() || x.limit.is_none() {
                unchanged(s, r)
            } else {
                let o = x.occupancy_permille->Some_0;
                let reported = x.limit->Some_0;
                match s {
                    Phase::Quiet { above } => {
                        let hits = streak(above, o >= high);
                        if hits < enter {
                            r == (Phase::Quiet { above: hits as u16 }, None)
                        } else {
                            &&& r.0 == (Phase::Open {
                                opened_at: Stamp::Now, limit: reported, peak: x.used, peak_permille: o,
                                below: 0, returning: 0, settling_since: None,
                            })
                            &&& r.1 == Some(EpisodeTransition::Opened {
                                used: x.used, limit: reported, occupancy_permille: o,
                            })
                        }
                    },
                    Phase::Open { opened_at, limit, peak, peak_permille, below, returning, settling_since } => {
                        let pending = settling_since.is_some();
                        let back = streak(returning, pending && o >= high);
                        let lows = streak(below, o < low);
                        let cancel = back >= enter;
                        let amount = if peak >= x.used { peak } else { x.used };
                        let height = if peak_permille >= o { peak_permille } else { o };
                        if pending && !cancel && settling_since->Some_0 >= dwell {
                            closed(amount, limit, height, opened_at, r)
                        } else {
                            let timer = if cancel { None }
                                else if pending { Some(Stamp::Keep) }
                                else if lows >= exit { Some(Stamp::Now) }
                                else { None };
                            &&& r.1.is_none()
                            &&& r.0 == (Phase::Open {
                                opened_at: Stamp::Keep, limit, peak: amount, peak_permille: height,
                                below: if cancel { 0u16 } else { lows as u16 },
                                returning: if cancel { 0u16 } else { back as u16 },
                                settling_since: timer,
                            })
                        }
                    },
                }
            }
        },
    }
}

pub open spec fn memory_edge(edge: Option<EpisodeTransition>, r: Option<PressureTransition>) -> bool {
    r == match edge {
        None => None,
        Some(EpisodeTransition::Opened { used, limit, occupancy_permille }) =>
            Some(PressureTransition::Opened { used_bytes: used, limit_bytes: limit, occupancy_permille }),
        Some(EpisodeTransition::Closed { peak, limit, peak_permille, duration_seconds }) =>
            Some(PressureTransition::Closed { peak_bytes: peak, limit_bytes: limit, peak_permille, duration_seconds }),
    }
}

pub open spec fn processor_edge(edge: Option<EpisodeTransition>, r: Option<CpuPressureTransition>) -> bool {
    r == match edge {
        None => None,
        Some(EpisodeTransition::Opened { used, limit, occupancy_permille }) =>
            Some(CpuPressureTransition::Opened {
                used_millis: used as u32, limit_millis: limit as u32, occupancy_permille,
            }),
        Some(EpisodeTransition::Closed { peak, limit, peak_permille, duration_seconds }) =>
            Some(CpuPressureTransition::Closed {
                peak_millis: peak as u32, limit_millis: limit as u32, peak_permille, duration_seconds,
            }),
    }
}

// Each fold receives its own elapsed times and policy. Neither edge suppresses the other.
pub open spec fn paired(processor: Input, bytes: Input, r: (Output, Output)) -> bool {
    stepped(processor, r.0) && stepped(bytes, r.1)
}
}
