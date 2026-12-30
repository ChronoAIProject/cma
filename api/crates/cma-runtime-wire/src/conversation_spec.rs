verus! {

pub closed spec fn locator_text(locator: &PermissionLocator) -> Seq<char> {
    locator.0@
}

pub open spec fn locator_text_rule(locator: &PermissionLocator, result: &str) -> bool {
    result@ == locator_text(locator)
}

}
