use vstd::string::StringSliceAdditionalSpecFns;
verus! {

pub open spec fn profile_decimal_power(n: nat) -> int
    decreases n
{
    if n == 0 { 1 } else { 10 * profile_decimal_power((n - 1) as nat) }
}

pub open spec fn profile_decimal_value(digits: Seq<u8>) -> int
    decreases digits.len()
{
    if digits.len() == 0 {
        0
    } else {
        10 * profile_decimal_value(digits.drop_last()) + (digits.last() as int - 48)
    }
}

pub open spec fn first_owned_profile_rule<T>(nested: Option<T>, outer: Option<T>, key: Option<T>, result: Option<T>) -> bool {
    &&& nested.is_some() ==> result == nested
    &&& nested.is_none() && outer.is_some() ==> result == outer
    &&& nested.is_none() && outer.is_none() ==> result == key
}

pub open spec fn profile_collection(kind: u8, name: &str) -> bool {
    match kind {
        0 => name@ == "sandbox_profile_revisions"@,
        1 => name@ == "workspace_profile_revisions"@,
        2 => name@ == "agent_profile_revisions"@,
        _ => false,
    }
}

pub open spec fn profile_optional_id(observed: Option<&str>, id: &str) -> bool {
    observed.is_some() && observed->Some_0@ == id@
}

pub open spec fn profile_decoded_key(prefix: Seq<u8>, revision: u64, key: Seq<u8>) -> bool {
    &&& key.len() == prefix.len() + 11
    &&& key.take(prefix.len() as int) =~= prefix
    &&& key[prefix.len() as int] == 58
    &&& {
        let digits = key.skip(prefix.len() as int + 1);
        &&& (forall |i: int| 0 <= i < digits.len() ==> 48 <= #[trigger] digits[i] <= 57)
        &&& profile_decimal_value(digits) == revision as int
    }
}

pub open spec fn profile_key_rule(id: &str, revision: u64, key: &str, result: bool) -> bool {
    result <==> profile_decoded_key(id.spec_bytes(), revision, key.spec_bytes())
}

pub open spec fn profile_revision_fields(
    id: &str, observation: ProfileRevisionObservation<'_>, revision: u64,
) -> bool {
    &&& 1 <= revision as int <= u32::MAX as int
    &&& observation.stored_revision == Some(revision)
    &&& observation.schema_valid
    &&& observation.content_document
    &&& profile_collection(observation.kind, observation.collection)
    &&& profile_optional_id(observation.stored_id, id)
    &&& profile_optional_id(observation.nested_id, id)
}

pub open spec fn profile_revision_rule(
    id: &str, observation: ProfileRevisionObservation<'_>, result: Option<u64>,
) -> bool {
    match (observation.nested_revision, observation.key) {
        (Some(revision), Some(key)) if profile_revision_fields(id, observation, revision) =>
            (result.is_none() || result == Some(revision))
            && profile_key_rule(id, revision, key, result.is_some()),
        _ => result.is_none(),
    }
}

pub open spec fn profile_reference_prefix_rule(id: &str, result: bool) -> bool {
    let bytes = id.spec_bytes();
    result <==> bytes.len() >= 4 && bytes[3] == 95 &&
        ((bytes[0], bytes[1], bytes[2]) == (97u8, 103u8, 112u8) ||
         (bytes[0], bytes[1], bytes[2]) == (119u8, 107u8, 112u8) ||
         (bytes[0], bytes[1], bytes[2]) == (115u8, 98u8, 112u8))
}

pub open spec fn profile_reference_rule(id: Option<&str>, legacy: Option<&str>, revision: Option<u64>, result: Option<(&str, u64)>) -> bool {
    let selected = if id.is_some() { id } else { legacy };
    match (selected, revision) {
        (Some(id), Some(revision)) => {
            &&& profile_reference_prefix_rule(id, result.is_some())
            &&& result.is_some() ==> result->Some_0.0@ == id@ && result->Some_0.1 == revision
        },
        _ => result.is_none(),
    }
}

}
