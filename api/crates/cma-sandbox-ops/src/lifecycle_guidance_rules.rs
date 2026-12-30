//! Version and ownership decisions for durable Agent guidance.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("lifecycle_guidance_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GuidanceVersion {
    V3,
    V4,
    V5,
    V6,
    V7,
    V8,
    V9,
}

// Rule — The latest enabled instruction version takes precedence, with version three as the default.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures guidance_version_rule(v4, v5, v6, v7, v8, v9, result)))]
pub fn guidance_version(
    v4: bool,
    v5: bool,
    v6: bool,
    v7: bool,
    v8: bool,
    v9: bool,
) -> GuidanceVersion {
    if v9 {
        GuidanceVersion::V9
    } else if v8 {
        GuidanceVersion::V8
    } else if v7 {
        GuidanceVersion::V7
    } else if v6 {
        GuidanceVersion::V6
    } else if v5 {
        GuidanceVersion::V5
    } else if v4 {
        GuidanceVersion::V4
    } else {
        GuidanceVersion::V3
    }
}

// Rule — A prepared admission adopts configured guidance only for aligned deployments or public GitHub reads.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures guidance_prepared_aligned_rule(aligned, public_reads, result)))]
pub fn guidance_prepared_aligned(aligned: bool, public_reads: bool) -> bool {
    aligned || public_reads
}

// Rule — The first exactly recognized prompt owns its durable revision; unmatched candidates have no revision.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures guidance_revision_rule(candidates, result)))]
pub fn guidance_revision(candidates: &[(bool, u32)]) -> Option<u32> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        0 <= index <= candidates.len(),
        forall|j: int| 0 <= j < index ==> !candidates@[j].0,
        decreases candidates.len() - index,
    ))]
    while index < candidates.len() {
        if candidates[index].0 {
            return Some(candidates[index].1);
        }
        index += 1;
    }
    None
}

// Rule — An exact managed prompt has no owner suffix; otherwise only the separately recognized separator identifies the owner text.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures guidance_owner_suffix_rule(exact, separated, result)))]
pub fn guidance_owner_suffix(exact: bool, separated: Option<&str>) -> Option<&str> {
    if exact {
        Some("")
    } else {
        separated
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GuidanceComposition {
    OwnerOnly,
    ManagedOnly,
    ManagedAndOwner,
}

// Rule — Only a nonempty owner suffix following managed guidance needs the original separator.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures guidance_composition_rule(managed, owner_empty, result)))]
pub fn guidance_composition(managed: bool, owner_empty: bool) -> GuidanceComposition {
    if !managed {
        GuidanceComposition::OwnerOnly
    } else if owner_empty {
        GuidanceComposition::ManagedOnly
    } else {
        GuidanceComposition::ManagedAndOwner
    }
}

// Rule — Owner edits retain captured guidance first, then the deployed baseline for an admitted revision, then observed current and profile guidance.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures guidance_authority_rule(pinned, generation, current, profile, baseline, result)))]
pub fn guidance_authority<'a>(
    pinned: Option<&'a str>,
    generation: u64,
    current: Option<&'a str>,
    profile: Option<&'a str>,
    baseline: &'a str,
) -> Option<&'a str> {
    if pinned.is_some() {
        pinned
    } else if generation >= 1 {
        Some(baseline)
    } else if current.is_some() {
        current
    } else {
        profile
    }
}

// Rule — A captured nonbaseline managed revision is pinned only when it is a recognized prepared prompt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures guidance_pinned_rule(recognized, baseline, result)))]
pub fn guidance_pinned(recognized: bool, baseline: bool) -> bool {
    recognized && !baseline
}

// Rule — Prepared prompt admission accepts the original empty, v1 and v2 prompts and every exact registered revision.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures guidance_prepared_prompt_rule(empty, v1, v2, recognized, result)))]
pub fn guidance_prepared_prompt(empty: bool, v1: bool, v2: bool, recognized: bool) -> bool {
    empty || v1 || v2 || recognized
}
