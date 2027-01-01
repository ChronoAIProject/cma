verus! {

pub open spec fn reclaimer_capture_fields_rule<Spec>(
    uid: Option<&str>, version: Option<&str>, generation: Option<i64>, object_spec: Option<Spec>,
    result: ReclaimerCaptureFields<Spec>,
) -> bool {
    let has_uid = uid is Some && uid->Some_0@.len() > 0;
    let has_version = version is Some && version->Some_0@.len() > 0;
    let has_generation = generation is Some && generation->Some_0 > 0;
    let complete_metadata = has_uid && has_version && has_generation;
    &&& (result is MissingUid) <==> !has_uid
    &&& (result is MissingVersion) <==> (has_uid && !has_version)
    &&& (result is MissingGeneration) <==> (has_uid && has_version && !has_generation)
    &&& (result is MissingObjectSpec) <==> (complete_metadata && object_spec is None)
    &&& (result is Captured) <==> (complete_metadata && object_spec is Some)
    &&& result is Captured ==> result == ReclaimerCaptureFields::Captured(
        uid->Some_0, version->Some_0, generation->Some_0, object_spec->Some_0,
    )
}

}
