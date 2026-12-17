use super::timing;
use crate::alv2::types::{Check, CheckOperator, FactValue, Manifest, Purpose, Row, Verdict};

struct Redline {
    row: Row,
    name: &'static str,
    entries: &'static [(&'static str, u32)],
}

const REDLINES: &[Redline] = &[
    Redline {
        row: Row::Row811A,
        name: "8.1-1A",
        entries: &[("p50", 1_800), ("p95", 4_000), ("hard_cap", 30_000)],
    },
    Redline {
        row: Row::Row811B,
        name: "8.1-1B",
        entries: &[("p50", 15_000), ("p95", 35_000), ("hard_cap", 120_000)],
    },
    Redline {
        row: Row::Row812,
        name: "8.1-2-create",
        entries: &[("p95", 2_000), ("impl_cap", 180_000)],
    },
    Redline {
        row: Row::Row812,
        name: "8.1-2-delete-active",
        entries: &[("p95", 1_500)],
    },
    Redline {
        row: Row::Row812,
        name: "8.1-2-delete-paused",
        entries: &[("p95", 80)],
    },
    Redline {
        row: Row::Row813,
        name: "8.1-3",
        entries: &[("p50", 1_200), ("p95", 3_000), ("hard_cap", 60_000)],
    },
    Redline {
        row: Row::Row814,
        name: "8.1-4-admit",
        entries: &[("p95", 40)],
    },
    Redline {
        row: Row::Row814,
        name: "8.1-4-interrupt",
        entries: &[("p95", 1_500), ("hard_cap", 5_000)],
    },
    Redline {
        row: Row::Row815,
        name: "8.1-5-stop",
        entries: &[("p95", 2_000)],
    },
    Redline {
        row: Row::Row815,
        name: "8.1-5-restart",
        entries: &[("p95", 3_500), ("impl_cap", 45_000)],
    },
    Redline {
        row: Row::Row815,
        name: "8.1-5-delete",
        entries: &[("p95", 2_000)],
    },
    Redline {
        row: Row::Row816,
        name: "8.1-6",
        entries: &[("p50", 1_500), ("p95", 4_000), ("hard_cap", 30_000)],
    },
    Redline {
        row: Row::Row817,
        name: "8.1-7",
        entries: &[("p50", 4_000), ("p95", 10_000), ("hard_cap", 90_000)],
    },
    Redline {
        row: Row::Row818,
        name: "8.1-8",
        entries: &[
            ("p50", 12_000),
            ("p95", 30_000),
            ("hard_cap", 120_000),
            ("old_img_cap", 60_000),
        ],
    },
    Redline {
        row: Row::Row819,
        name: "8.1-9-api",
        entries: &[("p95", 50)],
    },
    Redline {
        row: Row::Row819,
        name: "8.1-9-full",
        entries: &[("p95", 25_000), ("outbox_alert", 300_000)],
    },
    Redline {
        row: Row::Row821,
        name: "8.2-1-readyz",
        entries: &[("max", 2_000)],
    },
    Redline {
        row: Row::Row824,
        name: "8.2-4-takeover",
        entries: &[("max", 5_000)],
    },
    Redline {
        row: Row::Row832,
        name: "8.3-2-checkpoint",
        entries: &[("max", 15)],
    },
    Redline {
        row: Row::Row835,
        name: "8.3-5-resume",
        entries: &[("max", 300)],
    },
];

pub(super) fn checks(manifest: &Manifest) -> Vec<Check> {
    let mut results = Vec::new();
    for supplied in manifest.strict_redlines_ms.keys() {
        if !REDLINES.iter().any(|rule| rule.name == supplied) {
            results.push(check(supplied, Verdict::Fail, "unknown_strict_redline"));
        }
    }
    for rule in REDLINES {
        let supplied = manifest.strict_redlines_ms.get(rule.name);
        let required = manifest.purpose == Purpose::FullGate
            || manifest.cases.iter().any(|case| case.row_id == rule.row);
        let results_for_rule = match supplied {
            Some(entries) => {
                let same_length = entries.len() == rule.entries.len();
                let exact = same_length
                    && rule
                        .entries
                        .iter()
                        .all(|(name, bound)| entries.get(*name) == Some(&f64::from(*bound)));
                if exact {
                    (Verdict::Pass, "strict_redline_matches")
                } else {
                    (Verdict::Fail, "strict_redline_differs")
                }
            }
            None if required => (Verdict::Blocked, "missing_strict_redline"),
            None => continue,
        };
        results.push(check(rule.name, results_for_rule.0, results_for_rule.1));
    }
    results
}

fn check(name: &str, verdict: Verdict, reason: &'static str) -> Check {
    Check {
        check_id: timing::id(format!("strict_redline.{name}")),
        rule_ref: timing::id("manifest.strict_redlines_ms"),
        operator: CheckOperator::SetEq,
        expected: Some(FactValue::Bool(true)),
        observed: (verdict != Verdict::Blocked)
            .then_some(FactValue::Bool(verdict == Verdict::Pass)),
        unit: None,
        verdict,
        reason_code: timing::id(reason),
        sample_ids: Vec::new(),
        evidence_refs: Vec::new(),
    }
}
