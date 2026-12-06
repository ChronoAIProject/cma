use axum::{
    http::StatusCode,
    response::{Html, IntoResponse, Response},
};

use cmaeg_console::console::pages::signin;

use crate::console::headers::STYLE;

pub(crate) fn sign_in(status: StatusCode, return_to: &str, notice: Option<&str>) -> Response {
    (status, Html(signin::sign_in(STYLE, return_to, notice))).into_response()
}

pub(crate) fn signed_out(expired: bool) -> Response {
    (StatusCode::OK, Html(signin::signed_out(STYLE, expired))).into_response()
}
