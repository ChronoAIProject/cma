// The processed suffix grows by its next original coordinate.
macro_rules! extend_credential_roster_suffix {
    ($sequence:ident, $index:ident) => {
        ::vstd::prelude::proof! {
            let seq = $sequence;
            let i = $index;
            assert(seq.skip(i).to_set() =~= seq.skip(i + 1).to_set().insert(seq[i])) by {
                assert forall |a: (Seq<char>, Seq<char>, Option<Seq<char>>)| #[trigger] seq.skip(i).contains(a)
                    <==> (a == seq[i] || seq.skip(i + 1).contains(a)) by {
                    if seq.skip(i).contains(a) {
                        let j = choose |j: int| 0 <= j < seq.skip(i).len() && #[trigger] seq.skip(i)[j] == a;
                        if j > 0 {
                            assert(seq.skip(i + 1)[j - 1] == a);
                        }
                    } else if a == seq[i] {
                        assert(seq.skip(i)[0] == a);
                    } else if seq.skip(i + 1).contains(a) {
                        let j = choose |j: int| 0 <= j < seq.skip(i + 1).len() && #[trigger] seq.skip(i + 1)[j] == a;
                        assert(seq.skip(i)[j + 1] == a);
                    }
                }
            }
        }
    };
}

verus! {
use vstd::string::StringSliceAdditionalSpecFns;
use vstd::std_specs::cmp::PartialEqSpec;
use vstd::std_specs::hash::{hash_set_inv, obeys_key_model};
use vstd::laws_eq::obeys_deep_eq;
broadcast use {
    vstd::std_specs::hash::group_hash_axioms,
    vstd::laws_eq::group_laws_eq,
    vstd::seq_lib::group_seq_properties,
    vstd::set::group_set_lemmas,
    Seq::to_set_ensures,
    Set::lemma_map_contains,
};
pub open spec fn debt_envelope_rule(id: &str, key: &str, expected: &str, shard: i64, expected_shard: i64, attempts: i64, result: bool) -> bool {
    result <==> (id@ == expected@ && key@ == expected@ && shard == expected_shard && attempts >= 0)
}
pub open spec fn debt_origin_lineage_rule(resource: bool, same_sandbox: bool, admitted: u64, write: u64, result: bool) -> bool {
    result <==> ((resource ==> same_sandbox) && 0 < admitted <= write)
}
pub open spec fn sealed_roster_value(target: CredentialTarget) -> (Seq<char>, Seq<char>, Option<Seq<char>>) {
    match target {
        CredentialTarget::Key { provider_identity, provider_key_id } =>
            (provider_identity@, provider_key_id@, None),
        CredentialTarget::Mint { mint_op_id, provider_identity, request_digest } =>
            (provider_identity@, mint_op_id@, Some(request_digest@)),
    }
}

pub open spec fn sealed_roster_values(keys: Seq<CredentialTarget>) -> Seq<(Seq<char>, Seq<char>, Option<Seq<char>>)> {
    keys.map_values(|target: CredentialTarget| sealed_roster_value(target))
}

pub open spec fn sealed_credential_target_roster(captured: Seq<CredentialTarget>, expected: Seq<CredentialTarget>) -> bool {
    &&& captured.len() > 0
    &&& sealed_roster_values(captured).no_duplicates()
    &&& sealed_roster_values(captured).to_set() == sealed_roster_values(expected).to_set()
}

pub open spec fn sealed_credential_roster_rule(
    owner: &str, expected_owner: &str, sandbox: &str, expected_sandbox: &str,
    captured: Seq<CredentialTarget>, expected: Seq<CredentialTarget>, valid: bool,
) -> bool {
    valid <==> (owner@ == expected_owner@ && sandbox@ == expected_sandbox@
        && sealed_credential_target_roster(captured, expected))
}
pub open spec fn sealed_credential_entry_rule(connection: Option<&str>, grant_time: Option<u64>, issuance: bool, result: bool) -> bool {
    let reference_ok = match connection {
        Some(reference) => 0 < reference.spec_bytes().len() <= 128
            && !(exists |i: int| 0 <= i < reference@.len() && (#[trigger] reference@[i]).is_whitespace()),
        None => true,
    };
    result <==> (reference_ok && (grant_time.is_some() ==> grant_time.unwrap() > 0)
        && ((connection.is_some() || grant_time.is_some()) ==> issuance))
}
pub open spec fn sealed_issuance_provider_rule(
    target: SealedIssuanceTarget<'_>,
    issuance_operation: &str,
    issuance_digest: &str,
    generation: u64,
    selected: Option<&str>,
) -> bool {
    let allowed = 0 < generation <= i64::MAX as u64;
    match target {
        SealedIssuanceTarget::Key(provider) =>
            (selected == Some(provider) && allowed) || (selected is None && !allowed),
        SealedIssuanceTarget::Mint { operation, provider, digest } => {
            let exact = allowed && operation@ == issuance_operation@ && digest@ == issuance_digest@;
            (selected == Some(provider) && exact) || (selected is None && !exact)
        },
    }
}
pub open spec fn prepared_home_released_rule(released: bool, cleanup: Option<bool>, result: bool) -> bool {
    result <==> (released && cleanup != Some(false))
}
pub open spec fn slot_release_lineage_rule(same_operation: bool, released: u64, admitted: u64, current: u64, result: bool) -> bool {
    result <==> (admitted <= current && (same_operation ==> released == admitted) && (!same_operation ==> released < admitted))
}
pub open spec fn migrated_mint_payable_rule(mint: bool, keys: usize, unobserved: bool, result: bool) -> bool {
    result <==> (mint && keys == 0 && !unobserved)
}
pub open spec fn retirement_reservation_fence_rule(first: u64, retire: u64, reference: u64, result: bool) -> bool {
    result <==> (first <= reference < retire)
}
pub open spec fn failed_home_dispatch_rule(sandbox: bool, op: bool, fence: bool, marker: bool, single_send: bool, result: bool) -> bool {
    result <==> (sandbox && op && fence && marker && single_send)
}
}
