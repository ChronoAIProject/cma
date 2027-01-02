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


#[verifier::prophetic]
pub open spec fn capture_origin_answers<'a, H, O, E,
    A: FnOnce() -> Option<H>, F: FnOnce(&'a str, H) -> Result<O, E>,
>(
    validated: Result<(), E>, managed: bool, profile: Option<&'a str>, attachment: A, origin: F,
) -> bool {
    profile is Some && validated is Ok && !managed ==> {
        let image = profile.unwrap();
        &&& attachment.requires(())
        &&& exists|home: Option<H>| #[trigger] attachment.ensures((), home)
        &&& forall|first: Option<H>, second: Option<H>|
            #[trigger] attachment.ensures((), first) && #[trigger] attachment.ensures((), second)
                ==> first == second
        &&& forall|home: H| #[trigger] attachment.ensures((), Some(home)) ==> {
            &&& origin.requires((image, home))
            &&& exists|result: Result<O, E>| #[trigger] origin.ensures((image, home), result)
            &&& forall|first: Result<O, E>, second: Result<O, E>|
                #[trigger] origin.ensures((image, home), first) && #[trigger] origin.ensures((image, home), second)
                    ==> first == second
        }
    }
}

#[verifier::prophetic]
pub open spec fn capture_origin_rule<'a, H, O, E,
    A: FnOnce() -> Option<H>, F: FnOnce(&'a str, H) -> Result<O, E>,
>(
    validated: Result<(), E>, managed: bool, profile: Option<&'a str>, attachment: A, origin: F,
    invalid: E, result: Result<O, E>,
) -> bool {
    match validated {
        Err(error) => result == Err(error),
        Ok(()) => if profile is Some && !managed {
            let image = profile.unwrap();
            exists|home: Option<H>| #[trigger] attachment.ensures((), home)
                && match home {
                    None => result == Err(invalid),
                    Some(actual) => origin.ensures((image, actual), result),
                }
        } else {
            result == Err(invalid)
        },
    }
}

}
