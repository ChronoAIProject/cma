verus! {

pub const QUOTE_DIFFERS: &str = "quote differs from owner, Sandbox or maximum allocation";
pub const MISSING_RECEIPT: &str = "funding receipt missing";
pub const NOT_LIVE: &str = "confirmed coverage is not live";
pub const RENEWAL_MARGIN: u64 = 30;
pub const LIVENESS_SLACK: u64 = 2;

pub open spec fn sat_add_spec(left: u64, right: u64) -> u64 {
    if (right as int) <= (u64::MAX as int) - (left as int) {
        ((left as int) + (right as int)) as u64
    } else {
        u64::MAX
    }
}

pub open spec fn quote_matches_spec<R>(offer: QuoteOffer<'_, R>, ctx: QuoteContext<'_>) -> bool {
    offer.owner_id@ == ctx.owner_id@
        && offer.sandbox_id@ == ctx.sandbox_id@
        && offer.running == ctx.running
        && offer.cpu_millis == ctx.cpu_millis
        && offer.memory_mib == ctx.memory_mib
        && offer.disk_gib == ctx.disk_gib
        && offer.accept_before > ctx.now
}

pub open spec fn past_margin(input: ClockInput) -> bool {
    input matches ClockInput::Covering { covered_until, now }
        && covered_until > sat_add_spec(now, RENEWAL_MARGIN)
}

pub open spec fn clock_rest(input: ClockInput) -> ClockAction {
    match input {
        ClockInput::Covering { .. } => ClockAction::Renew,
        ClockInput::Unbilled => ClockAction::Unbilled,
        ClockInput::MissingReceipt => ClockAction::MissingReceipt(MISSING_RECEIPT),
        ClockInput::Sampled { coverage_start, covered_until, observed_now } =>
            if coverage_start > observed_now
                || covered_until <= sat_add_spec(observed_now, LIVENESS_SLACK)
            {
                ClockAction::NotLive(NOT_LIVE)
            } else {
                ClockAction::Live { until: covered_until }
            },
    }
}

pub open spec fn provision_quote_save_result<R>(
    offer: QuoteOffer<'_, R>,
    ctx: QuoteContext<'_>,
    action: QuoteAction<'_, R>,
) -> bool {
    &&& (!quote_matches_spec(offer, ctx) ==> action == QuoteAction::Invalid(QUOTE_DIFFERS))
    &&& ((action == QuoteAction::Save(offer) && quote_matches_spec(offer, ctx))
        <==> quote_matches_spec(offer, ctx))
}

pub open spec fn provision_coverage_clock_result(input: ClockInput, action: ClockAction) -> bool {
    &&& (!past_margin(input) ==> action == clock_rest(input))
    &&& ((action == ClockAction::SampleElapsed && past_margin(input)) <==> past_margin(input))
}

}
