#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("reclaimer_capture_fields_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReclaimerCaptureFields<'a, Spec> {
    MissingUid,
    MissingVersion,
    MissingGeneration,
    MissingObjectSpec,
    Captured(&'a str, &'a str, i64, Spec),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reclaimer_capture_fields_rule(
    uid, version, generation, object_spec, result
)))]
pub fn reclaimer_capture_fields<'a, Spec>(
    uid: Option<&'a str>,
    version: Option<&'a str>,
    generation: Option<i64>,
    object_spec: Option<Spec>,
) -> ReclaimerCaptureFields<'a, Spec> {
    let Some(uid) = uid else {
        return ReclaimerCaptureFields::MissingUid;
    };
    if uid.is_empty() {
        return ReclaimerCaptureFields::MissingUid;
    }
    let Some(version) = version else {
        return ReclaimerCaptureFields::MissingVersion;
    };
    if version.is_empty() {
        return ReclaimerCaptureFields::MissingVersion;
    }
    let Some(generation) = generation else {
        return ReclaimerCaptureFields::MissingGeneration;
    };
    if generation <= 0 {
        return ReclaimerCaptureFields::MissingGeneration;
    }
    let Some(object_spec) = object_spec else {
        return ReclaimerCaptureFields::MissingObjectSpec;
    };
    ReclaimerCaptureFields::Captured(uid, version, generation, object_spec)
}
