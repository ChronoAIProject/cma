use std::sync::Arc;

use cma_kit_telemetry::diagnostic_context::DiagnosticContext;

pub(crate) fn fields(context: &DiagnosticContext) -> (&str, &str, &'static str, &'static str) {
    (
        &context.route,
        &context.request_hash,
        context.worker,
        context.phase,
    )
}

pub(crate) const DEFAULT_CONTEXT: (&str, &str, &str, &str) = ("none", "none", "unattributed", "unspecified");

pub(crate) fn request_context() -> DiagnosticContext {
    DiagnosticContext {
        route: "/example/{record}".into(),
        request_hash: "Opaque-MiXed".into(),
        worker: "dispatcher",
        phase: "read",
    }
}

pub(crate) fn same_context(actual: &DiagnosticContext, expected: &DiagnosticContext) -> bool {
    fields(actual) == fields(expected)
        && Arc::ptr_eq(&actual.route, &expected.route)
        && Arc::ptr_eq(&actual.request_hash, &expected.request_hash)
}
