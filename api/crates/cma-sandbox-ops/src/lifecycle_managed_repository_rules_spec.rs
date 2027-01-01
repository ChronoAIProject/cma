verus! {

pub open spec fn lifecycle_managed_repository_matches_rule(
    request: LifecycleManagedRepositoryRequest, retained: Option<LifecycleManagedRepositoryPin>,
    result: bool,
) -> bool {
    result <==> match retained {
        None => true,
        Some(pin) =>
            (request.owner@, request.repository@, request.requirement)
            == (pin.owner@, pin.repository@, pin.requirement)
            && request.commit.is_some() && request.commit.unwrap()@ == pin.commit@
            && pin.service@ == "api-github"@
            && (request.connection.is_none() || request.connection.unwrap()@ == pin.connection@),
    }
}

pub open spec fn managed_image_selection<'a>(
    default: &'a str, retained: Option<&'a str>, requested: Option<&'a str>,
) -> &'a str {
    match retained {
        Some(image) => image,
        None => match requested {
            Some(image) => image,
            None => default,
        },
    }
}

pub open spec fn lifecycle_managed_image_rule(
    configured: Option<(&str, &[&str])>, retained: Option<&str>, requested: Option<&str>,
    result: LifecycleManagedImage,
) -> bool {
    match configured {
        None => result is Unconfigured,
        Some((default, qualified)) => {
            let selected = managed_image_selection(default, retained, requested);
            let supported =
                (requested.is_none() || requested.unwrap()@ == selected@)
                && (exists|i: int| 0 <= i < qualified@.len() && (#[trigger] qualified@[i])@ == selected@);
            match result {
                LifecycleManagedImage::Qualified(image) => supported && image == selected,
                LifecycleManagedImage::Unsupported => !supported,
                LifecycleManagedImage::Unconfigured => false,
            }
        },
    }
}

}
