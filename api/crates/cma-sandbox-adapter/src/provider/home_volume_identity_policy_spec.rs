use super::{
    home_export_job_shape::export_shape_matches_rule,
    home_snapshot_view_policy::{home_view_annotation_rule, home_view_metadata_rule},
    volume_policy::provider_dns_label_rule,
};

verus! {

pub open spec fn home_controller_alphanumeric(byte: u8) -> bool {
    b'a' <= byte <= b'z' || b'A' <= byte <= b'Z' || b'0' <= byte <= b'9'
}

pub open spec fn home_controller_label_byte(byte: u8) -> bool {
    home_controller_alphanumeric(byte) || byte == b'.' || byte == b'_' || byte == b'-'
}

pub open spec fn home_controller_label_rule(name: Seq<u8>, valid: bool) -> bool {
    valid == (0 < name.len() <= 63 && home_controller_alphanumeric(name[0])
        && home_controller_alphanumeric(name[name.len() - 1])
        && forall |i: int| 0 <= i < name.len() ==> home_controller_label_byte(#[trigger] name[i]))
}

pub open spec fn home_claim_origin_rule(
    origin_uid: &str, request_label: &str, observed_uid: Option<&str>, observed_label: Option<&str>,
    matches: bool,
) -> bool {
    matches == (observed_uid is Some && observed_uid->Some_0@ == origin_uid@
        && observed_label is Some && observed_label->Some_0@ == request_label@)
}

pub open spec fn home_claim_uid_rule(observed: Option<&str>, uid: Option<&str>) -> bool {
    if observed is Some && observed->Some_0@.len() > 0 {
        uid is Some && uid->Some_0@ == observed->Some_0@
    } else {
        uid is None
    }
}

pub open spec fn home_claim_mode_rule(mode: HomeClaimMode, allowed: bool) -> bool {
    allowed == (mode is LegacySnapshot)
}

pub open spec fn home_claim_scope_rule(namespace: Seq<u8>, controller: Seq<u8>, allowed: bool) -> bool {
    allowed == (provider_dns_label_rule(namespace, 63, true) && home_controller_label_rule(controller, true))
}

pub open spec fn home_claim_policy_rule(
    mode: HomeClaimMode, storage: Seq<u8>, template: Seq<u8>, allowed: bool,
) -> bool {
    allowed == (home_claim_mode_rule(mode, true)
        && provider_dns_label_rule(storage, 253, true) && provider_dns_label_rule(template, 253, true))
}

pub open spec fn home_claim_storage_rule(namespace: bool, shape: bool, policy: bool, matches: bool) -> bool {
    matches == (namespace && shape && policy)
}

pub open spec fn home_claim_identity_rule(
    expected: HomeViewMetadata, observed: HomeViewMetadata,
    request: Seq<ExportShapeField>, recorded: Seq<ExportShapeField>,
    digest: Option<&str>, observed_digest: Option<&str>, matches: bool,
) -> bool {
    matches == (home_view_metadata_rule(expected, observed, true)
        && export_shape_matches_rule(request, recorded, true)
        && home_view_annotation_rule(digest, observed_digest, true))
}

}
