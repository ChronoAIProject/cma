use cma_sandbox_ops::credential_provided_rules::*;
use vstd::prelude::*;

verus! {
pub fn check_supplied_replay_matches_rule(expected: SuppliedIdentity<'_>, observed: SuppliedIdentity<'_>) {
    let ghost owner = (expected.owner@, observed.owner@);
    let ghost bearer = (expected.bearer@, observed.bearer@);
    let matched = supplied_replay_matches(expected, observed);
    assert(matched ==> owner.0 == owner.1 && bearer.0 == bearer.1); // checks supplied_replay_matches_rule with credential_provided_client::check_supplied_replay_matches_rule in credential_provided::duplicate_supplied_key_requires_exact_durable_material
    let same = supplied_replay_matches(
        SuppliedIdentity { sandbox: "s", owner: "o", supplied_hash: Some("h"), grant_fingerprint: "g", bearer: "a" },
        SuppliedIdentity { sandbox: "s", owner: "o", supplied_hash: Some("h"), grant_fingerprint: "g", bearer: "a" },
    );
    assert(same);
    let changed = supplied_replay_matches(
        SuppliedIdentity { sandbox: "s", owner: "o", supplied_hash: Some("h"), grant_fingerprint: "g", bearer: "a" },
        SuppliedIdentity { sandbox: "s", owner: "o", supplied_hash: Some("h"), grant_fingerprint: "g", bearer: "b" },
    );
    assert(!changed);
}
}
