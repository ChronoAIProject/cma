use cma::store::account_erasure::profile_graph_rules::*;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn owned_profile_uses_first_lookup() {
    let nested = first_owned_profile(Some(11u64), Some(13), Some(17));
    let outer = first_owned_profile(None, Some(13u64), Some(17));
    let suffix = first_owned_profile(None, None, Some(17u64));
    let missing = first_owned_profile::<u64>(None, None, None);
    assert(nested == Some(11) && outer == Some(13) && suffix == Some(17) && missing.is_none()); // checks first_owned_profile_rule with owned_profile_uses_first_lookup in store::account_erasure::profile_refs::discovery::graph::retained_profile_revision_requires_exact_owned_key
}

pub fn profile_key_requires_exact_id_and_width(id: &str, key: &str)
    requires key.spec_bytes() =~= seq![97u8, 58u8, 48u8, 48u8, 48u8, 48u8, 48u8, 48u8, 48u8, 48u8, 48u8, 49u8],
             id.spec_bytes() =~= seq![97u8],
{
    proof! {
        let digits = key.spec_bytes().skip(2);
        assert(digits =~= seq![48u8,48u8,48u8,48u8,48u8,48u8,48u8,48u8,48u8,49u8]);
        assert(profile_decimal_value(seq![48u8,48u8,48u8,48u8,48u8,48u8,48u8,48u8,48u8,49u8]) == 1) by (compute);
        assert forall |i: int| 0 <= i < digits.len() implies 48 <= #[trigger] digits[i] <= 57 by {
            assert(i == 0 || i == 1 || i == 2 || i == 3 || i == 4 || i == 5 || i == 6 || i == 7 || i == 8 || i == 9);
        }
    }
    let same_id = profile_key_matches(id, 1, key);
    let wrong_revision = profile_key_matches(id, 2, key);
    assert(same_id && !wrong_revision); // checks profile_key_rule with profile_key_requires_exact_id_and_width in store::account_erasure::profile_refs::discovery::graph::retained_profile_revision_requires_exact_owned_key
}

pub fn owned_profile_rejects_wrong_collection_or_malformed_record(id: &str, key: &str)
    requires profile_decoded_key(id.spec_bytes(), 1, key.spec_bytes()),
{
    let observation = ProfileRevisionObservation {
        collection: "sandbox_profile_revisions", kind: 0, stored_id: Some(id),
        nested_id: Some(id), stored_revision: Some(1), nested_revision: Some(1),
        key: Some(key), schema_valid: true, content_document: true,
    };
    let confirmed = profile_revision(id, observation);
    let malformed = profile_revision(id, ProfileRevisionObservation { content_document: false, ..observation });
    let foreign = profile_revision(id, ProfileRevisionObservation { kind: 1, ..observation });
    assert(confirmed == Some(1) && malformed.is_none() && foreign.is_none()); // checks profile_revision_rule with owned_profile_rejects_wrong_collection_or_malformed_record in store::account_erasure::profile_refs::discovery::graph::retained_profile_revision_requires_exact_owned_key
}

pub fn profile_collect_admits_only_legacy_prefixes(a: &str, w: &str, sb: &str, x: &str)
    requires a.spec_bytes() =~= seq![97u8,103u8,112u8,95u8],
             w.spec_bytes() =~= seq![119u8,107u8,112u8,95u8],
             sb.spec_bytes() =~= seq![115u8,98u8,112u8,95u8],
             x.spec_bytes() =~= seq![103u8,108u8,100u8,95u8],
{
    let agent = profile_reference_prefix(a);
    let workspace = profile_reference_prefix(w);
    let sandbox = profile_reference_prefix(sb);
    let other = profile_reference_prefix(x);
    assert(agent && workspace && sandbox && !other); // checks profile_reference_prefix_rule with profile_collect_admits_only_legacy_prefixes in store::account_erasure::profile_refs::discovery::graph::retained_profile_reference_uses_the_first_decoded_id
}

pub fn profile_reference_does_not_fall_back_from_a_decoded_id(foreign_id: &str, fallback_id: &str)
    requires foreign_id.spec_bytes() =~= seq![102u8],
             fallback_id.spec_bytes() =~= seq![97u8,103u8,112u8,95u8],
{
    let foreign = profile_reference(Some(foreign_id), Some(fallback_id), Some(1));
    let fallback = profile_reference(None, Some(fallback_id), Some(2));
    let no_revision = profile_reference(Some(fallback_id), None, None);
    assert(foreign.is_none() && fallback.is_some() && fallback->Some_0.0@ == fallback_id@ && fallback->Some_0.1 == 2 && no_revision.is_none()); // checks profile_reference_rule with profile_reference_does_not_fall_back_from_a_decoded_id in store::account_erasure::profile_refs::discovery::graph::retained_profile_reference_uses_the_first_decoded_id
}

}
