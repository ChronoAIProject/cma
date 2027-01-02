use cma_operation_runner::fenced_timeout::provision_coverage_quote_rules::{
    provision_coverage_clock, provision_quote_save, ClockAction, ClockInput, QuoteAction,
    QuoteContext, QuoteOffer,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Receipt(u64);

fn offer(accept_before: u64, receipt: &Receipt) -> QuoteOffer<'_, Receipt> {
    QuoteOffer {
        quote_id: "quote",
        owner_id: "owner",
        sandbox_id: "sandbox",
        running: true,
        cpu_millis: 100,
        memory_mib: 200,
        disk_gib: 3,
        accept_before,
        receipt,
    }
}

fn context(now: u64) -> QuoteContext<'static> {
    QuoteContext {
        owner_id: "owner",
        sandbox_id: "sandbox",
        running: true,
        cpu_millis: 100,
        memory_mib: 200,
        disk_gib: 3,
        now,
    }
}

#[test]
fn quote_save_keeps_the_provider_receipt_and_rejects_the_boundary() {
    let differs = "quote differs from owner, Sandbox or maximum allocation";
    let first = Receipt(1);
    let second = Receipt(2);
    assert_eq!(
        provision_quote_save(offer(1_000, &first), context(1_000)),
        QuoteAction::Invalid(differs)
    );
    assert_eq!(
        provision_quote_save(offer(1_001, &first), context(1_000)),
        QuoteAction::Save(offer(1_001, &first))
    );
    assert_eq!(
        provision_quote_save(offer(1_001, &second), context(1_000)),
        QuoteAction::Save(offer(1_001, &second))
    );
    let mut foreign = offer(1_001, &first);
    foreign.owner_id = "other";
    assert_eq!(
        provision_quote_save(foreign, context(1_000)),
        QuoteAction::Invalid(differs)
    );
    let mut smaller = offer(1_001, &first);
    smaller.cpu_millis = 99;
    assert_eq!(
        provision_quote_save(smaller, context(1_000)),
        QuoteAction::Invalid(differs)
    );
    let mut stopped = offer(1_001, &first);
    stopped.running = false;
    assert_eq!(
        provision_quote_save(stopped, context(1_000)),
        QuoteAction::Invalid(differs)
    );
}

#[test]
fn coverage_clock_samples_after_fund_and_ties_the_margin() {
    let missing = "funding receipt missing";
    let stale = "confirmed coverage is not live";
    assert_eq!(
        provision_coverage_clock(ClockInput::Covering {
            covered_until: 1_030,
            now: 1_000,
        }),
        ClockAction::Renew
    );
    assert_eq!(
        provision_coverage_clock(ClockInput::Covering {
            covered_until: 1_031,
            now: 1_000,
        }),
        ClockAction::SampleElapsed
    );
    assert_eq!(
        provision_coverage_clock(ClockInput::Covering {
            covered_until: u64::MAX,
            now: u64::MAX - 10,
        }),
        ClockAction::Renew
    );
    assert_eq!(
        provision_coverage_clock(ClockInput::Unbilled),
        ClockAction::Unbilled
    );
    assert_eq!(
        provision_coverage_clock(ClockInput::MissingReceipt),
        ClockAction::MissingReceipt(missing)
    );
    assert_eq!(
        provision_coverage_clock(ClockInput::Sampled {
            coverage_start: 0,
            covered_until: 1_002,
            observed_now: 1_000,
        }),
        ClockAction::NotLive(stale)
    );
    assert_eq!(
        provision_coverage_clock(ClockInput::Sampled {
            coverage_start: 0,
            covered_until: 1_003,
            observed_now: 1_000,
        }),
        ClockAction::Live { until: 1_003 }
    );
    assert_eq!(
        provision_coverage_clock(ClockInput::Sampled {
            coverage_start: 1_000,
            covered_until: 2_000,
            observed_now: 1_000,
        }),
        ClockAction::Live { until: 2_000 }
    );
    assert_eq!(
        provision_coverage_clock(ClockInput::Sampled {
            coverage_start: 1_001,
            covered_until: 2_000,
            observed_now: 1_000,
        }),
        ClockAction::NotLive(stale)
    );
}
