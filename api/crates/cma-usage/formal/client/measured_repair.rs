use cma_usage::{
    repair_head_matches, repair_manifest_matches, repair_request_allowed, RepairManifestIndex,
    RepairScope,
};
use vstd::prelude::*;

verus! {

fn check_repair_request() {
    let last = repair_request_allowed(true, true, true, 9_223_372_036_854_660);
    assert(last); // checks repair_request_rule as export_repair_request with check_repair_request in measured_usage::measured_repair_preserves_custody_and_predecessor
    let above = repair_request_allowed(true, true, true, 9_223_372_036_854_720);
    let unaligned = repair_request_allowed(true, true, true, 121);
    let malformed = repair_request_allowed(true, true, false, 120);
    assert(!above && !unaligned && !malformed);
}

fn check_repair_manifest(has_hold: bool) {
    let matches = repair_manifest_matches(
        RepairManifestIndex {
            version: 1, has_hold, minute: 120, stream: "stream", source: "source",
            epoch: "epoch", owner: "owner", issuer: "issuer", namespace: "ns", sandbox: "sandbox",
        },
        RepairScope {
            minute: 120, stream: "stream", source: "source", epoch: "epoch",
            owner: "owner", issuer: "issuer", namespace: "ns", sandbox: "sandbox",
        },
    );
    assert(matches <==> !has_hold); // checks repair_manifest_rule as export_repair_manifest with check_repair_manifest in measured_usage::measured_repair_preserves_custody_and_predecessor
}

fn check_repair_head() {
    let exact = repair_head_matches("event", "event", true);
    assert(exact); // checks repair_head_rule as export_repair_head with check_repair_head in measured_usage::measured_repair_preserves_custody_and_predecessor
    let changed = repair_head_matches("event", "event", false);
    assert(!changed);
}

}
