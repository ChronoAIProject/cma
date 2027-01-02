use crate::credential_endpoint::binding_tool_endpoint_result;
use cma_types::resource_access::{digest_rule, has_non_whitespace};
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn retirement_credential_route_result(
    status: SandboxStatus, held: Option<&ActiveOpLease>, managed: bool, valid: bool,
) -> bool {
    valid <==> status is Retiring && held is Some && managed
}

pub open spec fn retirement_credential_admission_result(
    newer: u64, scope: &[u8; 32], previous: Option<u64>, updated: bool, candidate: &RetirementCredential<'_>, valid: bool,
) -> bool {
    let consent = candidate.granted_at_ms > newer;
    let same_scope = candidate.scope@ =~= scope@;
    valid <==> match (candidate.generation, previous) {
        (None, prior) => prior is None && consent && same_scope,
        (Some(next), Some(prior)) => same_scope && (next > prior || (next == prior && (consent || updated))),
        (Some(_), None) => updated || (same_scope && consent),
    }
}

pub open spec fn sandbox_credential_source_result(source: CredentialSource<'_>, valid: bool) -> bool {
    valid <==> (source is Managed)
        || (source matches CredentialSource::Provided(digest) && digest_rule(digest.spec_bytes()))
        || (source matches CredentialSource::Binding { identifier_valid, endpoint }
            && identifier_valid
            && binding_tool_endpoint_result(endpoint, true))
}

pub open spec fn supplied_prefix() -> Seq<u8> {
    seq![b'p', b'r', b'o', b'v', b'i', b'd', b'e', b'd', b'-']
}

pub open spec fn supplied_digest_at(key: Seq<u8>, expected: Seq<u8>, index: int) -> bool {
    let byte = key[index + 9];
    (48 <= byte <= 57 || 97 <= byte <= 102)
        && (expected.len() == 0 || byte == expected[index])
}

pub open spec fn supplied_credential_key_result(key: Seq<u8>, expected: Seq<u8>, valid: bool) -> bool {
    valid <==> key.len() == 73 && supplied_prefix().is_prefix_of(key)
        && (expected.len() == 0 || expected.len() == 64)
        && forall |i: int| 0 <= i < 64 ==> #[trigger] supplied_digest_at(key, expected, i)
}

pub open spec fn sandbox_credential_accepts_result(source: CredentialSource<'_>, authority: &RecordedCredential<'_>, valid: bool) -> bool {
    let key = authority.provider_key.spec_bytes();
    let supplied = authority.provider_version == 1 && authority.expiry.spec_bytes().len() == 0;
    valid <==> match source {
        CredentialSource::Managed => authority.expiry.spec_bytes().len() > 0,
        CredentialSource::Binding { .. } => supplied && sandbox_credential_source_result(source, true)
            && supplied_credential_key_result(key, seq![], true),
        CredentialSource::Provided(digest) => supplied && sandbox_credential_source_result(source, true)
            && supplied_credential_key_result(key, digest.spec_bytes(), true),
    }
}

pub open spec fn sandbox_credential_authority_result(source: CredentialSource<'_>, authority: &RecordedCredential<'_>, reserved: u64, valid: bool) -> bool {
    valid <==> sandbox_credential_accepts_result(source, authority, true)
        && 1 <= authority.generation <= reserved && has_non_whitespace(authority.provider_key@)
        && authority.provider_version > 0 && digest_rule(authority.grant_fingerprint.spec_bytes())
}

pub open spec fn sandbox_credential_access_result<G, S>(source: CredentialSource<'_>, grants: &[G], scope: Option<&S>, valid: bool) -> bool {
    valid <==> (grants@.len() > 0 || scope is Some ==> source is Managed)
}

pub open spec fn sandbox_credential_delivery_result<C>(delivered: bool, current: Option<&C>, pending: Option<u64>, reserved: u64, valid: bool) -> bool {
    valid <==> delivered == (current is Some) && (pending is None || pending == Some(reserved))
}

pub open spec fn sandbox_credential_debt_result(debt: &str, current: Option<&str>, pending: Option<&str>, valid: bool) -> bool {
    valid <==> has_non_whitespace(debt@)
        && !(current matches Some(key) && key@ == debt@)
        && !(pending matches Some(key) && key@ == debt@)
}

pub open spec fn sandbox_credential_work_result(fence: u64, installation: Option<&str>, valid: bool) -> bool {
    valid <==> fence > 0 && (installation is None
        || (installation matches Some(digest) && digest_rule(digest.spec_bytes())))
}

pub open spec fn sandbox_retirement_recovery_result(
    status: SandboxStatus, held: Option<&ActiveOpLease>, managed: bool,
    recovery: Option<RecordedRetirementRecovery<'_>>, valid: bool,
) -> bool {
    valid <==> recovery is None || (recovery matches Some(value)
        && retirement_credential_route_result(status, held, managed, true)
        && (value.admitted is None || (value.admitted matches Some(admitted)
            && retirement_credential_admission_result(
                value.newer_than_ms, value.expected_scope, value.previous_generation,
                value.authorization_updated, &admitted, true,
            ))))
}

}
