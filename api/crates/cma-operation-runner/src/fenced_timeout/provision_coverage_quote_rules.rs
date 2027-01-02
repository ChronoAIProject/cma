//! Quote retention and the post-fund clock for one cold coverage attempt.
//!
//! The saved quote keeps the caller's original receipt value. A window that
//! still reaches past the renewal margin does not finish on the pre-fund clock.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("provision_coverage_quote_rules_spec.rs");

/// One provider quote. `R` is the caller's original receipt, unchanged.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct QuoteOffer<'a, R> {
    pub quote_id: &'a str,
    pub owner_id: &'a str,
    pub sandbox_id: &'a str,
    pub running: bool,
    pub cpu_millis: u32,
    pub memory_mib: u32,
    pub disk_gib: u32,
    pub accept_before: u64,
    pub receipt: &'a R,
}

impl<'a, R> Copy for QuoteOffer<'a, R> {}

impl<'a, R> Clone for QuoteOffer<'a, R> {
    fn clone(&self) -> Self {
        *self
    }
}

/// The saved funding identity and maximum a quote must match.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QuoteContext<'a> {
    pub owner_id: &'a str,
    pub sandbox_id: &'a str,
    pub running: bool,
    pub cpu_millis: u32,
    pub memory_mib: u32,
    pub disk_gib: u32,
    pub now: u64,
}

/// Save the quote or refuse it with the caller's fixed text.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum QuoteAction<'a, R> {
    Save(QuoteOffer<'a, R>),
    Invalid(&'static str),
}

impl<'a, R> Copy for QuoteAction<'a, R> {}

impl<'a, R> Clone for QuoteAction<'a, R> {
    fn clone(&self) -> Self {
        *self
    }
}

/// The fund step's current window, or the sample taken after fund returns.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClockInput {
    Covering {
        covered_until: u64,
        now: u64,
    },
    Unbilled,
    MissingReceipt,
    Sampled {
        coverage_start: u64,
        covered_until: u64,
        observed_now: u64,
    },
}

/// Sample elapsed, continue the reservation, or answer from the post-fund clock.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClockAction {
    SampleElapsed,
    Renew,
    Unbilled,
    MissingReceipt(&'static str),
    NotLive(&'static str),
    Live { until: u64 },
}

#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures equal == (left@ == right@)))]
fn same_text(left: &str, right: &str) -> bool {
    left == right
}

#[cfg_attr(verus_keep_ghost, verus_spec(text => ensures text == QUOTE_DIFFERS))]
fn quote_differs_text() -> &'static str {
    "quote differs from owner, Sandbox or maximum allocation"
}

#[cfg_attr(verus_keep_ghost, verus_spec(text => ensures text == MISSING_RECEIPT))]
fn missing_receipt_text() -> &'static str {
    "funding receipt missing"
}

#[cfg_attr(verus_keep_ghost, verus_spec(text => ensures text == NOT_LIVE))]
fn not_live_text() -> &'static str {
    "confirmed coverage is not live"
}

#[cfg_attr(verus_keep_ghost, verus_spec(margin => ensures margin == RENEWAL_MARGIN))]
fn renewal_margin() -> u64 {
    30
}

#[cfg_attr(verus_keep_ghost, verus_spec(slack => ensures slack == LIVENESS_SLACK))]
fn liveness_slack() -> u64 {
    2
}

#[cfg_attr(verus_keep_ghost, verus_spec(sum => ensures sum == sat_add_spec(left, right)))]
fn sat_add(left: u64, right: u64) -> u64 {
    if right <= u64::MAX - left {
        left + right
    } else {
        u64::MAX
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures equal == quote_matches_spec(offer, ctx)))]
fn quote_matches<R>(offer: QuoteOffer<'_, R>, ctx: QuoteContext<'_>) -> bool {
    same_text(offer.owner_id, ctx.owner_id)
        && same_text(offer.sandbox_id, ctx.sandbox_id)
        && offer.running == ctx.running
        && offer.cpu_millis == ctx.cpu_millis
        && offer.memory_mib == ctx.memory_mib
        && offer.disk_gib == ctx.disk_gib
        && offer.accept_before > ctx.now
}

#[cfg_attr(verus_keep_ghost, verus_spec(past => ensures past == past_margin(input)))]
fn covering_past(input: ClockInput) -> bool {
    match input {
        ClockInput::Covering { covered_until, now } => {
            covered_until > sat_add(now, renewal_margin())
        }
        _ => false,
    }
}

/// Rule — Save a quote only when owner, Sandbox, maximum and expiry match, and keep its provider body.
#[cfg_attr(
    verus_keep_ghost,
    verus_spec(action => ensures provision_quote_save_result(offer, ctx, action))
)]
pub fn provision_quote_save<'a, R>(
    offer: QuoteOffer<'a, R>,
    ctx: QuoteContext<'_>,
) -> QuoteAction<'a, R> {
    if quote_matches(offer, ctx) {
        QuoteAction::Save(offer)
    } else {
        QuoteAction::Invalid(quote_differs_text())
    }
}

/// Rule — A covering window waits for the post-fund sample. Liveness uses that sample.
#[cfg_attr(
    verus_keep_ghost,
    verus_spec(action => ensures provision_coverage_clock_result(input, action))
)]
pub fn provision_coverage_clock(input: ClockInput) -> ClockAction {
    if covering_past(input) {
        return ClockAction::SampleElapsed;
    }
    match input {
        ClockInput::Covering { .. } => ClockAction::Renew,
        ClockInput::Unbilled => ClockAction::Unbilled,
        ClockInput::MissingReceipt => ClockAction::MissingReceipt(missing_receipt_text()),
        ClockInput::Sampled {
            coverage_start,
            covered_until,
            observed_now,
        } => {
            if coverage_start > observed_now
                || covered_until <= sat_add(observed_now, liveness_slack())
            {
                ClockAction::NotLive(not_live_text())
            } else {
                ClockAction::Live {
                    until: covered_until,
                }
            }
        }
    }
}
