use crate::{file_read::read_route_rule, file_write::same_fragment};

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


pub open spec fn internal_diagnostic_surface_rule(
    method: &str, path: &[u8], surface: Option<InternalDiagnostic>,
) -> bool {
    let live = method@ == "GET"@ && same_fragment(path@, b"/internal/agent-manager/v1/live/"@, 0);
    let control = method@ == "POST"@ && same_fragment(path@, b"/internal/agent-manager/v1/control/"@, 0);
    match surface {
        Some(InternalDiagnostic::Live) => live,
        Some(InternalDiagnostic::Control) => control,
        None => !live && !control,
    }
}


pub open spec fn diagnostic_request_version_rule(version: usize, accepted: bool) -> bool {
    accepted <==> version == 4
}

pub open spec fn diagnostic_live_id_rule<T>(
    surface: &DiagnosticSurface<T>, id: &Option<T>,
) -> bool {
    match id {
        Some(selected) => surface matches DiagnosticSurface::PeerLive(stored) && selected == stored,
        None => !(surface is PeerLive),
    }
}

pub open spec fn diagnostic_peer_surface_rule<T>(surface: &DiagnosticSurface<T>, peer: bool) -> bool {
    peer <==> surface is PeerLive || surface is PeerControl
}


pub open spec fn relay_path_ends(path: Seq<u8>, tail: Seq<u8>) -> bool {
    same_fragment(path, tail, path.len() - tail.len())
}

pub open spec fn peer_write_operation_rule(
    verified: bool, method: &str, path: &[u8], label: Option<&str>,
) -> bool {
    let v1 = verified && same_fragment(path@, b"/api/v1/agents/"@, 0);
    let v2 = verified && same_fragment(path@, b"/api/v2/agents/"@, 0);
    let patch = method@ == "PATCH"@;
    let post = method@ == "POST"@;
    let preferences = v1 && patch && relay_path_ends(path@, b"/preferences"@);
    let settings = v1 && patch && relay_path_ends(path@, b"/settings"@);
    let skills = v1 && post && relay_path_ends(path@, b"/skills"@);
    let control = v2 && post && relay_path_ends(path@, b"/controls"@);
    let interrupt = v2 && post && relay_path_ends(path@, b"/send-now"@);
    match label {
        Some(value) => {
            ||| preferences && value@ == "preferences"@
            ||| settings && value@ == "settings"@
            ||| skills && value@ == "skill_install"@
            ||| control && value@ == "response_control"@
            ||| interrupt && value@ == "queued_interrupt"@
        }
        None => !preferences && !settings && !skills && !control && !interrupt,
    }
}

pub open spec fn diagnostic_file_label_rule<T>(surface: &DiagnosticSurface<T>, label: &str) -> bool {
    label@ == if surface is FileRead { "read"@ } else { "write"@ }
}

pub open spec fn diagnostic_authorization_rule<T>(
    surface: &DiagnosticSurface<T>, record: bool,
) -> bool {
    record <==> surface is Settings || surface is Skills
}

}
