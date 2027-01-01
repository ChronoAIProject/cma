verus! {

pub open spec fn lifecycle_public_image_allocation_rule(
    writer: Option<bool>, managed: Option<bool>, image: Option<&str>,
    qualified: Option<&[&str]>, result: bool,
) -> bool {
    result <==> (
        writer == Some(true) && managed == Some(true) && image.is_some() && qualified.is_some()
        && exists|j: int| 0 <= j < qualified.unwrap()@.len()
            && (#[trigger] qualified.unwrap()@[j])@ == image.unwrap()@
    )
}

pub open spec fn lifecycle_public_pin_matches_rule(
    expected: LifecyclePublicPin<'_>, observed: LifecyclePublicResolution<'_>, result: bool,
) -> bool {
    result <==> match observed {
        LifecyclePublicResolution::Resolved(actual) =>
            actual.url@ == expected.url@ && actual.commit@ == expected.commit@,
        _ => false,
    }
}

}
