use axum::http::StatusCode;

use crate::console::source_changes::SourceAvailability;

pub(crate) use cmaeg_console::console::pages::detach::*;

/// The status and text of a source change this gateway cannot make now.
pub(crate) fn unavailable(availability: SourceAvailability) -> (StatusCode, &'static str) {
    match availability {
        SourceAvailability::Disabled => (
            StatusCode::BAD_REQUEST,
            "Source changes are disabled by the operator.",
        ),
        SourceAvailability::NotYetAvailable | SourceAvailability::Available => (
            StatusCode::NOT_IMPLEMENTED,
            "Source changes are not available in this gateway release yet. Nothing was changed.",
        ),
    }
}
