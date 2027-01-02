//! Service scopes for inline profiles and the credentials issued from them.
use crate::rules::id_already_seen;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("service_selection_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ServiceSource {
    Selected,
    Baseline,
    Provider,
}

// Rule — Grant selected and baseline integrations except provider services. Grant the managed service exactly for managed access.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures credential_service_rule(id, source, managed_access, managed, legacy_managed, subscription, result)
))]
pub fn credential_service(
    id: &str,
    source: ServiceSource,
    managed_access: bool,
    managed: &str,
    legacy_managed: &str,
    subscription: &str,
) -> bool {
    if id == managed {
        return managed_access;
    }
    matches!(source, ServiceSource::Selected | ServiceSource::Baseline)
        && id != legacy_managed
        && id != subscription
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ServiceRefusal {
    TooMany,
    InvalidName,
}

#[allow(clippy::needless_as_bytes)]
// Rule — Allow at most 64 submitted names before checking for blank text, controls or more than 256 bytes. Keep legacy entries verbatim. Otherwise start with the baseline and append first occurrences in order.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures inline_services_rule(requested, baseline, legacy, result)
))]
pub fn inline_services<'a>(
    requested: &'a [String],
    baseline: &[&'a str],
    legacy: bool,
) -> Result<Vec<&'a str>, ServiceRefusal> {
    if requested.len() > 64 {
        return Err(ServiceRefusal::TooMany);
    }
    let mut values = Vec::new();
    if !legacy {
        let mut j = 0;
        #[cfg_attr(verus_keep_ghost, verus_spec(
            invariant j <= baseline.len(), values@ == baseline@.take(j as int),
            decreases baseline.len() - j,
        ))]
        while j < baseline.len() {
            values.push(baseline[j]);
            #[cfg(verus_keep_ghost)]
            proof! { assert(values@ =~= baseline@.take(j + 1)); }
            j += 1;
        }
    }
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant i <= requested.len() <= 64,
            forall |j: int| 0 <= j < i ==> valid_service_name(#[trigger] requested@[j]),
            values@.map_values(|s: &str| s@) == service_prefix(requested@, baseline@, legacy, i as nat),
        decreases requested.len() - i,
    ))]
    while i < requested.len() {
        let name = requested[i].as_str();
        let nonblank = name.chars().any(
            #[cfg_attr(verus_keep_ghost, verus_spec(result: bool => ensures result == !ch.is_whitespace()))]
            |ch: char| !ch.is_whitespace(),
        );
        if !nonblank || name.as_bytes().len() > 256 || name.chars().any(
            #[cfg_attr(verus_keep_ghost, verus_spec(result: bool => ensures result == crate::rules::catalogue_control(ch)))]
            |ch: char| ch <= '\u{1f}' || ('\u{7f}'..='\u{9f}').contains(&ch),
        ) {
            #[cfg(verus_keep_ghost)]
            proof! { assert(!valid_service_name(requested@[i as int])); }
            return Err(ServiceRefusal::InvalidName);
        }
        #[cfg(verus_keep_ghost)]
        proof! {
            assert(valid_service_name(requested@[i as int]));
            service_membership(values@, name);
        }
        if legacy || !id_already_seen(&values, name) {
            values.push(name);
            #[cfg(verus_keep_ghost)]
            proof! {
                assert(values@.map_values(|s: &str| s@) =~=
                    service_prefix(requested@, baseline@, legacy, i as nat).push(name@));
            }
        }
        i += 1;
    }
    Ok(values)
}
