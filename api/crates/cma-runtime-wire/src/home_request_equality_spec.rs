use crate::home_volume::{volume_scope_text, HomeVolumeScope};

verus! {

pub open spec fn optional_scope_equal(a: &Option<HomeVolumeScope>, b: &Option<HomeVolumeScope>) -> bool {
    match (a, b) {
        (Some(l), Some(r)) => volume_scope_text(l) == volume_scope_text(r),
        (None, None) => true,
        _ => false,
    }
}

pub open spec fn volume_request_equal(a: &HomeVolumeRequest, b: &HomeVolumeRequest) -> bool {
    &&& (a.volume_id@, a.sandbox_id@) == (b.volume_id@, b.sandbox_id@)
    &&& (a.policy.mode, a.policy.storage_class@, a.policy.capacity_gib, a.policy.template_name@, a.policy.template_generation@)
        == (b.policy.mode, b.policy.storage_class@, b.policy.capacity_gib, b.policy.template_name@, b.policy.template_generation@)
    &&& optional_scope_equal(&a.scope, &b.scope)
}

}
