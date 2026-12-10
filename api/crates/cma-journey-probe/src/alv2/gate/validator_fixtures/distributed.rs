use super::{assess, verdict};
use crate::alv2::types::{CaseClass, Row, Verdict};

fn assert_distributed_caps(exceeded: Option<Row>) {
    let over = |row| u128::from(exceeded == Some(row));
    let expected = |row| {
        if exceeded == Some(row) {
            Verdict::Fail
        } else {
            Verdict::Pass
        }
    };
    for (row, variant, class, metric, cap) in [
        (
            Row::Row824,
            "takeover_20",
            CaseClass::Workload,
            "takeover",
            5_000_000_000,
        ),
        (
            Row::Row832,
            "repository_receipt",
            CaseClass::Conformance,
            "checkpoint",
            15_000_000,
        ),
    ] {
        let elapsed = [cap, cap + over(row), cap];
        let stats = assess(row, variant, class, &[(metric, &elapsed)])
            .pop()
            .unwrap();
        assert_eq!(stats.max_ns.unwrap().get(), elapsed[1]);
        assert_eq!(verdict(&stats, "max.case-1"), Verdict::Pass);
        assert_eq!(verdict(&stats, "max.case-2"), expected(row));
        assert_eq!(verdict(&stats, "max.case-3"), Verdict::Pass);
    }

    let stream = Row::Row835;
    let cap = 300_000_000;
    let on_bound = [cap; 3];
    let variant = [cap, cap + over(stream), cap];
    let stats = assess(
        stream,
        "sse_resume",
        CaseClass::Conformance,
        &[
            ("resume_1", &on_bound),
            ("resume_2", &on_bound),
            ("resume_3", &on_bound),
            ("resume_4", &on_bound),
            ("resume_5", &variant),
            ("gap_1", &on_bound),
            ("gap_2", &on_bound),
            ("gap_3", &on_bound),
            ("gap_4", &on_bound),
            ("gap_5", &on_bound),
        ],
    );
    for (index, metric) in stats[..5].iter().enumerate() {
        let (maximum, result) = if index == 4 {
            (variant[1], expected(stream))
        } else {
            (cap, Verdict::Pass)
        };
        assert_eq!(metric.max_ns.unwrap().get(), maximum);
        assert_eq!(verdict(metric, "max.case-1"), Verdict::Pass);
        assert_eq!(verdict(metric, "max.case-2"), result);
        assert_eq!(verdict(metric, "max.case-3"), Verdict::Pass);
    }
}

#[test]
fn f19_distributed_timing_uses_inclusive_per_case_maxima() {
    assert_distributed_caps(None);
}

#[test]
fn f20_each_distributed_timing_maximum_rejects_one_extra_nanosecond() {
    for row in [Row::Row824, Row::Row832, Row::Row835] {
        assert_distributed_caps(Some(row));
    }
}
