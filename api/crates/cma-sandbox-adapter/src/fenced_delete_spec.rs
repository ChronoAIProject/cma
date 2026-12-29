verus! {

pub open spec fn delete_fence_rule(
    uid: Option<String>,
    resource_version: Option<String>,
    result: Result<(String, String), DeleteFenceRefusal>,
) -> bool {
    let has_uid = uid.is_some() && uid->Some_0@.len() > 0;
    let has_version = resource_version.is_some() && resource_version->Some_0@.len() > 0;
    if !has_uid {
        result == Err(DeleteFenceRefusal::MissingUid)
    } else if !has_version {
        result == Err(DeleteFenceRefusal::MissingResourceVersion)
    } else {
        result.is_ok()
            && result->Ok_0.0@ == uid->Some_0@
            && result->Ok_0.1@ == resource_version->Some_0@
    }
}

}
