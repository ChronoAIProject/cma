use super::{
    home_export_job_shape::{export_shapes_match, ExportShapeField, HomeClaimMode},
    home_snapshot_view_policy::{home_view_annotations_match, home_view_metadata_matches, HomeViewMetadata},
    volume_policy::provider_dns_label,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
use super::{
    home_export_job_shape::export_shape_matches_rule,
    home_snapshot_view_policy::{home_view_annotation_rule, home_view_metadata_rule},
    volume_policy::provider_dns_label_rule,
};

#[cfg(verus_keep_ghost)]
include!("home_volume_identity_policy_spec.rs");

// Kubernetes v1.32.0 staging/src/k8s.io/apimachinery/pkg/util/validation/validation.go declares the 63-byte label grammar.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures home_controller_label_rule(name@, valid)))]
pub fn home_controller_label_allowed(name: &[u8]) -> bool {
    if name.is_empty() || name.len() > 63 || !name[0].is_ascii_alphanumeric()
        || !name[name.len() - 1].is_ascii_alphanumeric()
    {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant 0 < name@.len() <= 63,
            home_controller_alphanumeric(name@[0]),
            home_controller_alphanumeric(name@[name@.len() - 1]),
            index <= name@.len(),
            forall |i: int| 0 <= i < index ==> home_controller_label_byte(#[trigger] name@[i]),
        decreases name@.len() - index,
    ))]
    while index < name.len() {
        let byte = name[index];
        if !byte.is_ascii_alphanumeric() && !matches!(byte, b'.' | b'_' | b'-') {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!home_controller_label_byte(name@[index as int]));
                assert(!home_controller_label_rule(name@, true)) by {
                    if home_controller_label_rule(name@, true) {
                        assert(home_controller_label_byte(name@[index as int]));
                    }
                };
            }
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures home_claim_origin_rule(
    origin_uid, request_label, observed_uid, observed_label, matches
)))]
pub fn home_claim_origin_matches(
    origin_uid: &str,
    request_label: &str,
    observed_uid: Option<&str>,
    observed_label: Option<&str>,
) -> bool {
    observed_uid == Some(origin_uid) && observed_label == Some(request_label)
}

#[cfg_attr(verus_keep_ghost, verus_spec(uid => ensures home_claim_uid_rule(observed, uid)))]
pub fn qualified_home_claim_uid(observed: Option<&str>) -> Option<&str> {
    match observed {
        Some(uid) if !uid.is_empty() => Some(uid),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures home_claim_mode_rule(mode, allowed)))]
pub fn home_claim_mode_allowed(mode: HomeClaimMode) -> bool {
    matches!(mode, HomeClaimMode::LegacySnapshot)
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures home_claim_scope_rule(namespace@, controller@, allowed)))]
pub fn home_claim_scope_allowed(namespace: &[u8], controller: &[u8]) -> bool {
    provider_dns_label(namespace, 63) && home_controller_label_allowed(controller)
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures home_claim_policy_rule(mode, storage@, template@, allowed)))]
pub fn home_claim_policy_allowed(mode: HomeClaimMode, storage: &[u8], template: &[u8]) -> bool {
    home_claim_mode_allowed(mode)
        && provider_dns_label(storage, 253)
        && provider_dns_label(template, 253)
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures home_claim_storage_rule(namespace, shape, policy, matches)))]
pub fn home_claim_storage_matches(namespace: bool, shape: bool, policy: bool) -> bool {
    namespace && shape && policy
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures home_claim_identity_rule(
    expected, observed, request@, recorded@, digest, observed_digest, matches,
)))]
pub fn home_claim_identity_matches(
    expected: HomeViewMetadata<'_>,
    observed: HomeViewMetadata<'_>,
    request: &[ExportShapeField<'_>],
    recorded: &[ExportShapeField<'_>],
    digest: Option<&str>,
    observed_digest: Option<&str>,
) -> bool {
    home_view_metadata_matches(expected, observed)
        && export_shapes_match(request, recorded)
        && home_view_annotations_match(digest, observed_digest)
}
