verus! {

pub open spec fn native_inspection_home_rule<Home>(
    home: Option<(Home, AttachmentHomeMode)>,
    result: Option<Home>,
) -> bool {
    match home {
        Some((home, mode)) if mode != AttachmentHomeMode::Legacy => result == Some(home),
        _ => result is None,
    }
}

pub open spec fn context_refresh_home_rule<Home>(
    home: Option<(Home, AttachmentHomeMode)>,
    result: Option<Home>,
) -> bool {
    match home {
        Some((home, mode)) if mode == AttachmentHomeMode::Full => result == Some(home),
        _ => result is None,
    }
}

pub open spec fn retained_context_tool_binding_rule<Source, Binding>(
    source: Option<Source>,
    binding: Option<Binding>,
    result: Option<(Source, Binding)>,
) -> bool {
    if source is Some && binding is Some {
        result == Some((source->Some_0, binding->Some_0))
    } else {
        result is None
    }
}

pub open spec fn native_inspection_path_rule<Inspection, Prepared>(
    observation: Option<Inspection>, prepared: Prepared, consolidated: bool,
    result: NativeInspectionPath<Inspection, Prepared>,
) -> bool {
    match result {
        NativeInspectionPath::Observed(observed, selected) =>
            observation == Some(observed) && selected == prepared,
        NativeInspectionPath::Consolidated(selected) =>
            observation is None && consolidated && selected == prepared,
        NativeInspectionPath::Generic => observation is None && !consolidated,
    }
}

pub open spec fn generic_inspection_path_rule<Observation, Home>(
    observation: Option<Observation>, home: Option<Home>,
    result: GenericInspectionPath<Observation>,
) -> bool {
    match result {
        GenericInspectionPath::Missing => observation is None,
        GenericInspectionPath::WithoutStatus(observed) => observation == Some(observed) && home is None,
        GenericInspectionPath::WithStatus(observed) => observation == Some(observed) && home is Some,
    }
}

}
