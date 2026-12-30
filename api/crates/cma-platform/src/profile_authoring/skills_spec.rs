use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn catalogue_skill_id_rule(id: &str, result: bool) -> bool {
    crate::rules::skill_id_rule(id.spec_bytes(), result)
}

pub open spec fn catalogue_release_key_rule(version: &str, result: Option<(u64, u64)>) -> bool {
    crate::rules::release_key_rule(version.spec_bytes(), result)
}

}
