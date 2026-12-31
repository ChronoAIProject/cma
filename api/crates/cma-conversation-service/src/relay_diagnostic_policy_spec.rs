use crate::file_read::read_route_rule;

verus! {

pub open spec fn relay_recovery_outcome_rule(status: Option<u16>, outcome: &str) -> bool {
    &&& (outcome@ == "started"@ <==> status is None)
    &&& (outcome@ == "recovered"@ <==> (status matches Some(code) && 200 <= code < 300))
    &&& (outcome@ == "refused"@ <==> (status matches Some(code) && (code < 200 || 300 <= code)))
}


pub open spec fn relay_diagnostic_target_rule<T>(
    surface: &DiagnosticSurface<T>, status: u16, target: &Option<DiagnosticSurface<T>>,
) -> bool {
    let unavailable_only = surface is PeerControl || surface is Settings || surface is Skills;
    match target {
        None => unavailable_only && status != 503,
        Some(selected) => selected == surface && (!unavailable_only || status == 503),
    }
}


pub open spec fn public_diagnostic_surface_rule<T>(
    method: &str, operation: Option<&str>, surface: &Option<DiagnosticSurface<T>>,
) -> bool {
    let environment = method@ == "GET"@ && (operation matches Some(route) && route@ == "environment"@);
    let skills = (method@ == "GET"@ || method@ == "HEAD"@)
        && (operation matches Some(route) && route@ == "skills"@);
    let settings = method@ == "PATCH"@ && (operation matches Some(route) && route@ == "settings"@);
    let write = method@ == "POST"@ && (operation matches Some(route) && route@ == "files"@);
    let read = read_route_rule(method, operation, true);
    match surface {
        Some(DiagnosticSurface::Environment) => environment,
        Some(DiagnosticSurface::Skills) => skills,
        Some(DiagnosticSurface::Settings) => settings,
        Some(DiagnosticSurface::FileWrite) => write,
        Some(DiagnosticSurface::FileRead) => read,
        None => !environment && !skills && !settings && !write && !read,
        _ => false,
    }
}

}
