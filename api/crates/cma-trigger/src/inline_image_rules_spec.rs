verus! {

pub open spec fn inline_image_mode_result(machine_included: bool,has_image: bool,result: bool) -> bool {
    result == !(machine_included && has_image)
}

pub open spec fn inline_image_same_selection(requested: InlineImageSelection,saved: InlineImageSelection) -> bool {
    requested.id@ == saved.id@ && match (requested.version,saved.version) {
        (Some(left),Some(right)) => left@ == right@,
        (None,None) => true,
        _ => false,
    }
}

pub open spec fn inline_image_pin_result(requested: InlineImageSelection,saved: Option<InlineImageSelection>,
    result: Option<&str>) -> bool {
    match saved {
        Some(image) if inline_image_same_selection(requested,image) => match (image.reference,result) {
            (Some(stored),Some(pin)) => pin@ == stored@,
            (None,None) => true,
            _ => false,
        },
        _ => result is None,
    }
}

pub open spec fn inline_image_reuse_result(requested: Option<InlineImageSelection>,saved: Option<InlineImageSelection>,
    uses_machine: bool,settings_match: bool,result: bool) -> bool {
    result == (!uses_machine && settings_match && match (requested,saved) {
        (Some(requested),Some(saved)) => inline_image_same_selection(requested,saved)
            && match (requested.reference,saved.reference) {
                (Some(supplied),Some(reference)) => supplied@ == reference@,
                (None,Some(_)) => true,
                _ => false,
            },
        _ => false,
    })
}
}

verus! {

pub open spec fn inline_image_refusal_result(failure: InlineImageFailure, result: InlineImageRefusal) -> bool {
    &&& (result is AccessDenied) == (failure is Forbidden || failure is AccessDenied)
    &&& (result is SignInRequired) == (failure is SignInRequired)
    &&& (result is SelectionUnsupported) == (failure is SelectionUnsupported)
    &&& (result is Unavailable) == (failure is Unavailable)
}

pub open spec fn inline_target_preparation_result<Target>(
    inline: Option<(Target, bool)>, result: InlineTargetPreparation<Target>,
) -> bool {
    match inline {
        None => result is PassThrough,
        Some((target, allowed)) =>
            if !allowed {
                result is RefuseImageConflict
            } else {
                result == InlineTargetPreparation::Materialize(target)
            },
    }
}
}
