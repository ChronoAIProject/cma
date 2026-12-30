use cma_usage::{
    rebuild_delay, rebuild_head_allows, rebuild_manifest_matches, rebuild_minute, MinuteOutcome,
    RebuildCoordinateError, RebuildScope,
};
use vstd::prelude::*;

verus! {

fn check_rebuild_minute() {
    let negative = rebuild_minute(false, -60);
    assert(negative == Err(RebuildCoordinateError::NegativeMinute));
    let valid = rebuild_minute(true, 120);
    let unaligned = rebuild_minute(true, 121);
    assert(unaligned == Err(RebuildCoordinateError::InvalidScope)); // checks rebuild_minute_rule as export_rebuild_minute with check_rebuild_minute in measured_usage::measured_rebuild_preserves_retained_authority
    let foreign = rebuild_minute(false, 120);
    assert(valid == Ok(120) && foreign == Err(RebuildCoordinateError::InvalidScope));
}

fn check_rebuild_head() {
    let exact = rebuild_head_allows(true, true, 3, 3);
    let same_revision = rebuild_head_allows(false, true, 3, 3);
    assert(exact && !same_revision); // checks rebuild_head_rule as export_rebuild_head with check_rebuild_head in measured_usage::measured_rebuild_preserves_retained_authority
    let next = rebuild_head_allows(false, true, 3, 4);
    let foreign = rebuild_head_allows(false, false, 3, 4);
    assert(next && !foreign);
}

fn check_rebuild_manifest() {
    let scope = RebuildScope { minute: 120, stream: "stream", source: "source", epoch: "epoch", owner: "owner", namespace: "namespace" };
    let missing = rebuild_manifest_matches(1, false, false, scope, scope, true);
    assert(!missing);
    let exact = rebuild_manifest_matches(1, false, true, scope, scope, true);
    assert(exact); // checks rebuild_manifest_rule as export_rebuild_manifest with check_rebuild_manifest in measured_usage::measured_rebuild_preserves_retained_authority
    let held = rebuild_manifest_matches(1, true, true, scope, scope, true);
    assert(!held);
}

fn check_rebuild_delay() {
    let retry = rebuild_delay(MinuteOutcome::Retry("refresh_hold_pending"));
    assert(retry == Some(60_000)); // checks rebuild_delay_rule as export_rebuild_delay with check_rebuild_delay in measured_usage::measured_rebuild_preserves_retained_authority
    let staged = rebuild_delay(MinuteOutcome::Staged);
    let held = rebuild_delay(MinuteOutcome::Held("unproved"));
    assert(staged.is_none() && held.is_none());
}

}
