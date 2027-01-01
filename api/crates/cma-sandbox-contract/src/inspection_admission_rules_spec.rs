verus! {

pub open spec fn inspection_pending_rule<T>(mode: &InspectionMode<T>, result: Option<&T>) -> bool {
    &&& result.is_some() <==> mode is Pending
    &&& match mode {
        InspectionMode::Pending(watch) => result == Some(watch),
        _ => true,
    }
}

pub open spec fn inspection_fallback_rule<T>(mode: &InspectionMode<T>, result: bool) -> bool {
    result <==> !(mode is Ready) && !(mode is Pending)
}

pub open spec fn inspection_ready_rule(observed: Option<bool>, result: bool) -> bool {
    result <==> observed != Some(false)
}

}
