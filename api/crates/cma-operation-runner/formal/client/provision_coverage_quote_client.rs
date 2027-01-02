use cma_operation_runner::fenced_timeout::provision_coverage_quote_rules::{
    past_margin, provision_coverage_clock, provision_quote_save, quote_matches_spec, ClockAction,
    ClockInput, QuoteAction, QuoteContext, QuoteOffer,
};
use vstd::prelude::*;

verus! {

pub fn check_provision_quote_save<'a, R>(offer: QuoteOffer<'a, R>, ctx: QuoteContext<'_>) {
    let action = provision_quote_save(offer, ctx);
    assert((action == QuoteAction::Save(offer) && quote_matches_spec(offer, ctx)) <==> quote_matches_spec(offer, ctx)); // checks provision_quote_save_result with provision_coverage_quote_client::check_provision_quote_save in fenced_timeout::provision_coverage_quote::quote_save_keeps_the_provider_receipt_and_rejects_the_boundary
}

pub fn check_provision_coverage_clock(input: ClockInput) {
    let action = provision_coverage_clock(input);
    assert((action == ClockAction::SampleElapsed && past_margin(input)) <==> past_margin(input)); // checks provision_coverage_clock_result with provision_coverage_quote_client::check_provision_coverage_clock in fenced_timeout::provision_coverage_quote::coverage_clock_samples_after_fund_and_ties_the_margin
}

}
