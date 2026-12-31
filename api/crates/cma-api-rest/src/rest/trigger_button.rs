//! A placement-bound iframe for browsers that omit Sec-Fetch-User on navigation.

use axum::{
    extract::{Path, RawQuery, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{Html, IntoResponse, Response},
};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use url::Url;

#[cfg(test)]
mod tests;

#[cfg(test)]
#[test]
fn csp_allows_one_https_host_and_port() {
    assert_eq!(
        https_origin("https://docs.example:8443/readme").as_deref(),
        Some("https://docs.example:8443")
    );
    for source in [
        "https://*.example",
        "https://docs.example;script-src",
        "https://user@docs.example",
        "http://docs.example",
    ] {
        assert_eq!(https_origin(source), None);
    }
}

use crate::trigger_button_rules::{
    button_https_origin, button_post_headers, button_referrer_header, button_referrer_plan,
    button_text, registered_button_parent, ReferrerPlan,
};

use super::{
    trigger_entry::{
        header_is, navigation, navigation_headers, observe_header, private_headers, redirect,
    },
    TriggerAssetsState,
};

// Script and style are constant. All dynamic data lives in validated attributes.
const SCRIPT: &str = r#"const button=document.querySelector("button");
const form=button.form;
const targetOrigin=form.dataset.origin;
if(window.top!==window&&window.parent===window.top&&document.referrer&&new URL(document.referrer).origin===targetOrigin&&navigator.userActivation){
  form.addEventListener("submit",event=>event.preventDefault());
  button.addEventListener("click",event=>{
    if(event.isTrusted&&navigator.userActivation.isActive&&document.visibilityState==="visible")form.submit();
  });
  button.disabled=false;
  window.parent.postMessage({type:"cma:trigger-button-ready",placementId:form.dataset.placement},targetOrigin);
}"#;
const STYLE: &str = r#":root{color-scheme:dark;--ink:#1b1a1f;--accent:#d3f56a}
body,form{margin:0;background:transparent}
button{display:flex;align-items:center;justify-content:center;gap:7px;width:100%;height:34px;box-sizing:border-box;padding:0 8px;color:var(--accent);background:var(--ink);border:1px solid currentColor;border-radius:7px;font:600 13px/1.2 system-ui,sans-serif;white-space:nowrap;cursor:pointer}
button:enabled:hover{background:color-mix(in srgb,var(--accent) 10%,var(--ink))}
button:enabled:active{background:color-mix(in srgb,var(--accent) 20%,var(--ink))}
button:focus-visible{outline:2px solid currentColor;outline-offset:-4px}
button:disabled{visibility:hidden}
svg{flex:none}"#;
const MARK: &str = r##"<svg width="20" height="20" aria-hidden="true" xmlns="http://www.w3.org/2000/svg" viewBox="0 0 40 40" shape-rendering="crispEdges"><path fill="#1b1a1f" d="M10 4h19v4h-19zM6 8h28v3h-28zM3 11h34v1h-34zM2 12h36v19h-36zM5 31h7v1h-7zM17 31h7v4h-7zM28 31h7v1h-7zM6 32h6v3h-6zM29 32h5v3h-5z"/><path fill="#d3f56a" d="M11 8h18v3h-18zM10 11h19v1h-19zM6 12h28v3h-28zM6 15h11v6h-11zM20 15h6v6h-6zM29 15h5v6h-5zM6 21h28v7h-28zM6 28h6v3h-6zM18 28h6v3h-6zM29 28h5v3h-5z"/></svg>"##;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Options {
    lang: Option<String>,
    label: Option<String>,
}

impl Options {
    // formal: core — Apply the proved decoded option pairing. | serde_urlencoded | trigger_button_rules::button_text
    fn text(query: &str) -> Option<(&'static str, &'static str)> {
        let options = serde_urlencoded::from_str::<Self>(query).ok()?;
        button_text(options.lang.as_deref(), options.label.as_deref())
    }
}

// formal: core — Validate actual Url parser observations before canonical origin serialization. | Url | trigger_button_rules::button_https_origin
fn https_origin(value: &str) -> Option<String> {
    let url = Url::parse(value).ok()?;
    button_https_origin(
        url.scheme(),
        url.username(),
        url.password(),
        url.host_str().map(str::as_bytes),
    )
    .then(|| url.origin().ascii_serialization())
}

// formal: core — Read the actual ordered header fields and return the proved single decoded value. | HeaderMap | trigger_button_rules::button_referrer_header
fn referrer(headers: &HeaderMap) -> Option<&str> {
    let mut values = headers.get_all(header::REFERER).iter();
    let first = values.next().and_then(|field| field.to_str().ok());
    button_referrer_header(first, values.next().is_some())
}

// formal: core — Apply the exact literal origin or placement path decision before parsing the selected suffix. | HeaderMap, Url and serde_urlencoded | trigger_button_rules::button_referrer_plan
fn button_referrer(headers: &HeaderMap, origin: &Url, public_id: &str, placement_id: &str) -> bool {
    let Some(value) = referrer(headers) else {
        return false;
    };
    // WebKit sends the complete same-origin URL here, Chromium only the origin.
    match button_referrer_plan(
        value.as_bytes(),
        origin.as_str().as_bytes(),
        public_id.as_bytes(),
        placement_id.as_bytes(),
    ) {
        ReferrerPlan::AcceptOrigin => true,
        ReferrerPlan::CheckOptions(start) => Options::text(&value[start..]).is_some(),
        ReferrerPlan::Refuse => false,
    }
}

fn render(origin: &str, public_id: &str, placement_id: &str, lang: &str, text: &str) -> Response {
    let markup = format!(
        r#"<!doctype html><html lang="{lang}"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>{text}</title><style>{STYLE}</style></head><body><form method="post" target="_top" action="/api/v1/triggers/public/{public_id}/open/{placement_id}" data-origin="{origin}" data-placement="{placement_id}"><button type="button" disabled>{MARK}{text}</button></form><script>{SCRIPT}</script></body></html>"#
    );
    let mut response = Html(markup).into_response();
    let hash = |text: &str| STANDARD.encode(Sha256::digest(text.as_bytes()));
    let policy = format!(
        "default-src 'none'; base-uri 'none'; frame-ancestors {origin}; form-action 'self'; script-src 'sha256-{}'; style-src 'sha256-{}'; sandbox allow-forms allow-same-origin allow-scripts allow-top-navigation-by-user-activation",
        hash(SCRIPT), hash(STYLE)
    );
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_str(&policy).expect("validated origin"),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    response
}

#[utoipa::path(
    get, path = "/api/v1/triggers/public/{public_id}/button/{placement_id}", tag = "triggers",
    params(("public_id" = String, Path), ("placement_id" = String, Path),
           ("lang" = Option<String>, Query, description = "en (default) or zh"),
           ("label" = Option<String>, Query, description = "open (default) or try")),
    responses((status = 200, description = "Button for the registered embedding origin", content_type = "text/html", body = String),
              (status = 400), (status = 403), (status = 404), (status = 503)),
    security(())
)]
// formal: core — Check navigation, parse options and retain the exact registered parent before rendering the iframe. | Axum, Url, serde_urlencoded and async navigation | trigger_button_rules::registered_button_parent
pub(super) async fn read(
    State(state): State<TriggerAssetsState>,
    Path((public_id, placement_id)): Path<(String, String)>,
    RawQuery(query): RawQuery,
    headers: HeaderMap,
) -> Response {
    let result = async {
        if !navigation_headers(&headers, "iframe") {
            return Err(StatusCode::FORBIDDEN);
        }
        let parent = referrer(&headers)
            .and_then(https_origin)
            .ok_or(StatusCode::FORBIDDEN)?;
        let (lang, text) =
            Options::text(query.as_deref().unwrap_or_default()).ok_or(StatusCode::BAD_REQUEST)?;
        let (_, placement) = navigation(&state, &public_id, &placement_id).await?;
        if !registered_button_parent(
            https_origin(&placement.source_url).as_deref(),
            &parent,
            observe_header(&headers, "origin"),
        ) {
            return Err(StatusCode::FORBIDDEN);
        }
        Ok(render(&parent, &public_id, &placement_id, lang, text))
    }
    .await;
    let mut response = result.unwrap_or_else(IntoResponse::into_response);
    private_headers(&mut response);
    // no-referrer would strip the Origin of the form POST in WebKit.
    response.headers_mut().insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("strict-origin"),
    );
    response
}

#[utoipa::path(
    post, path = "/api/v1/triggers/public/{public_id}/open/{placement_id}", tag = "triggers",
    params(("public_id" = String, Path), ("placement_id" = String, Path)),
    responses((status = 303, description = "Record same-origin button navigation without starting a Launch"),
              (status = 403), (status = 404), (status = 503)),
    security(())
)]
// formal: core — Require the exact document navigation and validated button referrer before redirecting. | Axum, Url and async redirect | trigger_button_rules::button_referrer_plan, trigger_button_rules::button_post_headers
pub(super) async fn open(
    State(state): State<TriggerAssetsState>,
    Path((public_id, placement_id)): Path<(String, String)>,
    headers: HeaderMap,
) -> Response {
    let origin = state.public_origin();
    // A browser can omit Sec-Fetch-User on a real iframe-to-top form submission.
    // Only the same-origin, sandboxed document receives the form and its click handler.
    if !navigation_headers(&headers, "document")
        || !header_is(&headers, "origin", &origin.origin().ascii_serialization())
        || !button_referrer(&headers, origin, &public_id, &placement_id)
        || !button_post_headers(
            observe_header(&headers, "sec-fetch-site"),
            observe_header(&headers, "content-type"),
            observe_header(&headers, "sec-fetch-user"),
        )
    {
        let mut denied = StatusCode::FORBIDDEN.into_response();
        private_headers(&mut denied);
        return denied;
    }
    redirect(&state, &public_id, &placement_id, true).await
}
