verus! {

pub open spec fn usage_save_custody_rule<T>(
    acquisition: Option<&T>,
    protocol_present: bool,
    plan: &UsageSaveCustody<'_, T>,
) -> bool {
    &&& plan.retain_authority_floor <==> acquisition.is_some() && protocol_present
    &&& (plan.write is Replacement) <==> acquisition.is_none()
    &&& plan.write matches UsageSaveWrite::Acquisition(filter) ==> acquisition == Some(filter)
}

pub open spec fn usage_save_image_fence_rule(
    previous_origin: Option<u8>,
    next_origin: Option<u8>,
    previous_image: Option<&str>,
    next_image: Option<&str>,
    fence: bool,
) -> bool {
    let same_image = match (previous_image, next_image) {
        (Some(previous), Some(next)) => previous@ == next@,
        (None, None) => true,
        _ => false,
    };
    fence <==> !(previous_origin == next_origin && same_image)
}

pub open spec fn usage_source_dispatch_rule(
    previous: Option<&SandboxUsage>,
    expected: (u64, u64),
    dispatch: UsageSourceDispatch<'_>,
) -> bool {
    let diverged = previous matches Some(state)
        && (state.source_seq != expected.0 || state.source_revision != expected.1);
    &&& (dispatch is Rebaseline) <==> diverged
    &&& dispatch matches UsageSourceDispatch::Rebaseline(prior) ==> previous == Some(prior)
    &&& dispatch matches UsageSourceDispatch::ReadMode(prior) ==> previous == prior
}

}
