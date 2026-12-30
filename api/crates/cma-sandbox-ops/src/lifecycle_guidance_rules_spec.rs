verus! {
pub open spec fn guidance_version_rule(v4: bool, v5: bool, v6: bool, v7: bool, v8: bool, v9: bool, result: GuidanceVersion) -> bool {
    match result {
        GuidanceVersion::V9 => v9,
        GuidanceVersion::V8 => !v9 && v8,
        GuidanceVersion::V7 => !v9 && !v8 && v7,
        GuidanceVersion::V6 => !v9 && !v8 && !v7 && v6,
        GuidanceVersion::V5 => !v9 && !v8 && !v7 && !v6 && v5,
        GuidanceVersion::V4 => !v9 && !v8 && !v7 && !v6 && !v5 && v4,
        GuidanceVersion::V3 => !(v9 || v8 || v7 || v6 || v5 || v4),
    }
}
pub open spec fn guidance_prepared_aligned_rule(aligned: bool, public_reads: bool, result: bool) -> bool {
    !result <==> (!aligned && !public_reads)
}
pub open spec fn guidance_revision_rule(candidates: &[(bool, u32)], result: Option<u32>) -> bool {
    match result {
        Some(revision) => exists|i: int| 0 <= i < candidates@.len() && candidates@[i].0 && candidates@[i].1 == revision && (forall|j: int| 0 <= j < i ==> !candidates@[j].0),
        None => forall|j: int| 0 <= j < candidates@.len() ==> !candidates@[j].0,
    }
}
pub open spec fn guidance_owner_suffix_rule(exact: bool, separated: Option<&str>, result: Option<&str>) -> bool {
    (exact ==> result.is_some() && result.unwrap()@ == ""@) && (!exact ==> result == separated)
}
pub open spec fn guidance_composition_rule(managed: bool, owner_empty: bool, result: GuidanceComposition) -> bool {
    match result {
        GuidanceComposition::OwnerOnly => !managed,
        GuidanceComposition::ManagedOnly => managed && owner_empty,
        GuidanceComposition::ManagedAndOwner => managed && !owner_empty,
    }
}
pub open spec fn guidance_authority_rule(pinned: Option<&str>, generation: u64, current: Option<&str>, profile: Option<&str>, baseline: &str, result: Option<&str>) -> bool {
    (pinned.is_some() ==> result == pinned)
    && (pinned.is_none() && generation >= 1 ==> result.is_some() && result.unwrap()@ == baseline@)
    && (pinned.is_none() && generation == 0 && current.is_some() ==> result == current)
    && (pinned.is_none() && generation == 0 && current.is_none() ==> result == profile)
}
pub open spec fn guidance_pinned_rule(recognized: bool, baseline: bool, result: bool) -> bool {
    result <==> (recognized && !baseline)
}
pub open spec fn guidance_prepared_prompt_rule(empty: bool, v1: bool, v2: bool, recognized: bool, result: bool) -> bool {
    !result <==> !(empty || v1 || v2 || recognized)
}
}
