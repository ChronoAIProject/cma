verus! {

pub open spec fn effective_image_rule(
    managed: bool, effective: Option<&str>, profile: Option<&str>, image: Option<&str>,
) -> bool {
    &&& (managed ==> image is None)
    &&& (!managed && effective is Some ==> image == effective)
    &&& (!managed && effective is None ==> image == profile)
}

pub open spec fn binding_image_rule(
    managed: bool, bound: Option<&str>, machine: Option<&str>, effective: Option<&str>,
    profile: Option<&str>, image: Option<&str>,
) -> bool {
    &&& (managed && bound is Some ==> image == bound)
    &&& (managed && bound is None && machine is Some ==> image == machine)
    &&& (managed && bound is None && machine is None ==> image == profile)
    &&& (!managed && effective is None ==> image == profile)
    &&& (!managed && effective is Some && bound is Some ==> image == bound)
    &&& (!managed && effective is Some && bound is None ==> image == effective)
}

pub open spec fn custom_capture_image_rule(managed: bool, profile: Option<&str>, selected: Option<&str>) -> bool {
    &&& (managed ==> selected is None)
    &&& (!managed ==> selected == profile)
}

}
