use vstd::prelude::*;

verus! {
pub open spec fn pressure_stamp_selected<T>(action: Stamp, previous: T, at: T, result: T) -> bool {
    result == if action == Stamp::Keep { previous } else { at }
}

pub open spec fn pressure_timestamps_installed<T>(
    old: Phase<T>, next: Phase<Stamp>, at: T, result: Phase<T>,
) -> bool {
    let (start, timer) = match old {
        Phase::Quiet { .. } => (at, at),
        Phase::Open { opened_at, settling_since, .. } =>
            (opened_at, if settling_since.is_some() { settling_since->Some_0 } else { at }),
    };
    result == match next {
        Phase::Quiet { above } => Phase::Quiet { above },
        Phase::Open { opened_at, limit, peak_permille, peak, below, returning, settling_since } =>
            Phase::Open {
                opened_at: if opened_at == Stamp::Keep { start } else { at },
                limit, peak_permille, peak, below, returning,
                settling_since: match settling_since {
                    None => None,
                    Some(Stamp::Keep) => Some(timer),
                    Some(Stamp::Now) => Some(at),
                },
            },
    }
}
}
