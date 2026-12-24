//! Definitions that move to `cma-api-rest`.

pub(crate) fn tool_exit_codes(headers: &axum::http::HeaderMap) -> bool {
    preference(headers, "cma-tool-exit-codes")
}

pub(crate) fn preference(headers: &axum::http::HeaderMap, requested: &str) -> bool {
    headers.get_all("prefer").iter().any(|value| {
        value.to_str().is_ok_and(|value| {
            value
                .split(',')
                .any(|token| token.trim().eq_ignore_ascii_case(requested))
        })
    })
}
