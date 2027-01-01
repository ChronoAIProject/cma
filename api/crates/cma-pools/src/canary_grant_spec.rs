use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn canonical_canary_digest_rule(digest: &str, valid: bool) -> bool {
    let bytes = digest.spec_bytes();
    valid <==> (bytes.len() == 64
        && forall |i: int| 0 <= i < bytes.len() ==> crate::runtime_pointer::hex_digit(#[trigger] bytes[i]))
}

pub open spec fn canary_grant_matches_rule(
    recorded: &CanaryGrantRecord<'_>, expected: &CanaryGrantIdentity<'_>, allowed: bool,
) -> bool {
    let stored = recorded.identity;
    allowed <==> (recorded.state is Issued
        && stored.id@ == expected.id@
        && stored.release_key@ == expected.release_key@
        && stored.manifest_digest@ == expected.manifest_digest@
        && stored.descriptor_sha256@ == expected.descriptor_sha256@
        && stored.policy_revision == expected.policy_revision
        && canonical_canary_digest_rule(recorded.consent_sha256, true))
}


pub open spec fn canary_revision_successor_rule(revision: i64, next: Option<i64>) -> bool {
    &&& (next is None <==> revision == i64::MAX)
    &&& (next matches Some(value) ==> value as int == revision as int + 1)
}

pub open spec fn canary_issuance_revision_rule(
    stored: &CanaryGrantIssuance<'_>,
    stored_revision: i64,
    state: &CanaryGrantState,
    requested: &CanaryGrantIssuance<'_>,
    expected_revision: i64,
    result: Option<i64>,
) -> bool {
    let original = stored_revision as int - if state is Issued { 0int } else { 1int };
    let same_request = stored.release_key@ == requested.release_key@
        && stored.policy_revision == requested.policy_revision
        && stored.consent_sha256@ == requested.consent_sha256@
        && stored.expires_at_ms == requested.expires_at_ms;
    let matches = i64::MIN <= original <= i64::MAX
        && original == expected_revision as int + 1 && same_request;
    &&& (result is Some <==> matches)
    &&& (result matches Some(revision) ==> revision as int == original)
}

}
