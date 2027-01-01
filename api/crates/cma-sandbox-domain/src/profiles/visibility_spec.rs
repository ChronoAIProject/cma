verus! {

pub open spec fn profile_visibility_tag(visibility: ProfileVisibility, tag: &str) -> bool {
    match visibility {
        ProfileVisibility::Private => tag@ == "private"@,
        ProfileVisibility::Public => tag@ == "public"@,
    }
}

}
