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

}
