verus! {
pub open spec fn accepted_image_permit_rule<P>(
    effect: ImageUpdateEffect, observed: Confirmed<Option<P>>, result: Option<(ImageUpdateEffect, P)>,
) -> bool {
    match result {
        Some((selected, value)) => selected == effect
            && (observed == Confirmed::Applied(Some(value))
                || observed == Confirmed::Replayed(Some(value))),
        None => observed == Confirmed::Applied(None) || observed == Confirmed::Replayed(None)
            || observed is StaleFence || observed is Superseded,
    }
}
}
