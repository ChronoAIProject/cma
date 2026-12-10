#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::alv2) enum Class {
    Sla,
    FaultOrConformance,
    Workload,
    Conformance,
}

pub(in crate::alv2) struct Measurement {
    pub key: &'static str,
    pub p50_max_ns: Option<u64>,
    pub p95_max_ns: Option<u64>,
    pub max_ns: Option<u64>,
    pub max_exclusive: bool,
    pub min_ns: Option<u64>,
}

impl Measurement {
    fn valid(&self) -> bool {
        let limits = [self.p50_max_ns, self.p95_max_ns, self.max_ns];
        !self.key.is_empty()
            && limits.into_iter().flatten().is_sorted()
            && self
                .min_ns
                .zip(self.max_ns)
                .is_none_or(|(min, max)| min <= max)
    }
}

pub(in crate::alv2) struct Variant {
    pub name: &'static str,
    pub class: Class,
    pub minimum_cases: usize,
    pub minimum_processes: usize,
    pub measurements: &'static [Measurement],
    pub fault_kinds: &'static [&'static str],
}

pub(in crate::alv2) struct Row {
    pub id: &'static str,
    pub variants: &'static [Variant],
    pub replay_operations: &'static [&'static str],
}

pub(super) const MIN_SLA_CASES: usize = 100;
pub(super) const MIN_TRIALS: usize = 3;
pub(super) const MIN_REALISM_CASES: usize = 1;

mod distributed_rows;
mod operation_rows;

pub(super) static ROWS: [&Row; 19] = [
    &operation_rows::WARM_CREATE,
    &operation_rows::COLD_CREATE,
    &operation_rows::WORKSPACE,
    &operation_rows::AGENT_START,
    &operation_rows::TURN,
    &operation_rows::AGENT_LIFECYCLE,
    &operation_rows::PAUSE,
    &operation_rows::REVIVE,
    &operation_rows::UPDATE,
    &operation_rows::RETIRE,
    &distributed_rows::READINESS,
    &distributed_rows::MIXED,
    &distributed_rows::IDLE,
    &distributed_rows::TAKEOVER,
    &distributed_rows::PUBLIC_REPLAY,
    &distributed_rows::RUNTIME_RECEIPT,
    &distributed_rows::SETTLEMENT,
    &distributed_rows::STALE_AUTHORITY,
    &distributed_rows::STREAM_RESUME,
];

pub(in crate::alv2) fn row(id: &str) -> Option<&'static Row> {
    ROWS.iter().copied().find(|row| row.id == id)
}

impl Row {
    pub fn minimum_cases(&self) -> usize {
        self.variants
            .iter()
            .map(|variant| variant.minimum_cases)
            .sum::<usize>()
            + self.replay_operations.len() * MIN_TRIALS
            + MIN_REALISM_CASES
    }

    pub fn valid(&self) -> bool {
        let mut names = std::collections::BTreeSet::new();
        let unique_variants = self.variants.iter().all(|variant| {
            let mut measurements = std::collections::BTreeSet::new();
            let mut faults = std::collections::BTreeSet::new();
            let count_matches = match variant.class {
                Class::Sla => {
                    variant.minimum_cases == MIN_SLA_CASES && variant.minimum_processes == 0
                }
                Class::Workload if variant.minimum_processes > 0 => {
                    variant.minimum_cases == 1 && variant.minimum_processes == MIN_TRIALS
                }
                _ => variant.minimum_cases == MIN_TRIALS && variant.minimum_processes == 0,
            };
            names.insert(variant.name.to_owned())
                && count_matches
                && variant
                    .measurements
                    .iter()
                    .all(|measurement| measurement.valid() && measurements.insert(measurement.key))
                && variant
                    .fault_kinds
                    .iter()
                    .all(|fault| faults.insert(*fault))
        });
        unique_variants
            && self
                .replay_operations
                .iter()
                .all(|operation| names.insert(format!("operation_replay_{operation}")))
    }
}

const fn milliseconds(value: Option<u64>) -> Option<u64> {
    match value {
        Some(value) => Some(value * 1_000_000),
        None => None,
    }
}

const fn timing(
    key: &'static str,
    p50_ms: Option<u64>,
    p95_ms: Option<u64>,
    max_ms: Option<u64>,
) -> Measurement {
    Measurement {
        key,
        p50_max_ns: milliseconds(p50_ms),
        p95_max_ns: milliseconds(p95_ms),
        max_ns: milliseconds(max_ms),
        max_exclusive: false,
        min_ns: None,
    }
}

const fn strict_maximum(key: &'static str, max_ms: u64) -> Measurement {
    Measurement {
        max_exclusive: true,
        ..timing(key, None, None, Some(max_ms))
    }
}

const fn window(min_ms: u64) -> Measurement {
    Measurement {
        min_ns: milliseconds(Some(min_ms)),
        ..timing("window", None, None, None)
    }
}

const fn variant(
    name: &'static str,
    class: Class,
    measurements: &'static [Measurement],
    fault_kinds: &'static [&'static str],
) -> Variant {
    Variant {
        name,
        class,
        minimum_cases: match class {
            Class::Sla => MIN_SLA_CASES,
            _ => MIN_TRIALS,
        },
        minimum_processes: 0,
        measurements,
        fault_kinds,
    }
}

const fn sla(name: &'static str, measurements: &'static [Measurement]) -> Variant {
    variant(name, Class::Sla, measurements, &[])
}

const fn fault(name: &'static str, fault_kinds: &'static [&'static str]) -> Variant {
    variant(name, Class::FaultOrConformance, &[], fault_kinds)
}
