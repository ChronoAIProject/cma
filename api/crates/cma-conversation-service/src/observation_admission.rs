//! Peer-only admission envelope. Its HTTP headers acknowledge capacity and
//! custody; its bounded first record carries the eventual public response head.
//! The public caller never sees the envelope or a premature successful status.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("observation_admission_spec.rs");

// Rule — Only one version field with the single byte 1 negotiates the private read envelope.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures negotiated_read_rule(count, version, result)))]
pub fn negotiated_read(count: usize, version: Option<&str>) -> bool {
    count == 1 && matches!(version, Some(value) if value == "1")
}

// Rule — The public head excludes the peer envelope and all seven transport fields.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures visible_read_field_rule(name, result)))]
pub fn visible_read_field(name: &str) -> bool {
    name != "x-cma-read-admission"
        && name != "connection"
        && name != "transfer-encoding"
        && name != "keep-alive"
        && name != "upgrade"
        && name != "proxy-authenticate"
        && name != "proxy-authorization"
        && name != "trailer"
}

// Rule — Raw and encoded public metadata each fit in 64 KiB including the exact ceiling.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures head_limit_rule(length, result)))]
pub fn head_limit(length: usize) -> bool {
    length <= 65536
}

// Rule — Reject an empty or oversized envelope before allocating its first record.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures record_limit_rule(length, result)))]
pub fn record_limit(length: usize) -> bool {
    length != 0 && head_limit(length)
}

// Rule — A valid HTTP status in the informational class cannot terminate a public response.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures head_status_rule(status, result)))]
pub fn head_status(status: u16) -> bool {
    status < 100 || status >= 200
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PeerHead {
    Legacy,
    Decode,
    Refuse,
}

// Rule — Missing negotiation retains the legacy reply. Decode only a single supported marker on HTTP 200.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures peer_head_rule(status, count, version, result)))]
pub fn peer_head(status: u16, count: usize, version: Option<&str>) -> PeerHead {
    if count == 0 {
        PeerHead::Legacy
    } else if status == 200 && negotiated_read(count, version) {
        PeerHead::Decode
    } else {
        PeerHead::Refuse
    }
}

// Rule — Only successful responses with the normalized event stream media type participate in drain and telemetry.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures event_mime_rule(status, media, result)))]
pub fn event_mime(status: u16, media: Option<&str>) -> bool {
    status >= 200 && status < 300 && matches!(media, Some(value) if value == "text/event-stream")
}

// Rule — An absolute API path uses either one of two AGUI operations or the v2 collection and exact child endpoints.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures observation_route_rule(first, root, version, collection, component, suffix, result)))]
pub fn observation_route(
    first: &str,
    root: &str,
    version: &str,
    collection: &str,
    component: Option<&str>,
    suffix: Option<&str>,
) -> bool {
    if !first.is_empty() || root != "api" {
        return false;
    }
    if version == "v1" {
        return collection == "agui"
            && suffix.is_none()
            && matches!(component, Some(value) if value == "events" || value == "run");
    }
    if version != "v2" {
        return false;
    }
    match suffix {
        None => collection == "responses" && component.is_none(),
        Some(operation) => {
            component.is_some()
                && ((collection == "responses" && operation == "events")
                    || (collection == "agents" && operation == "responses"))
        }
    }
}

// Rule — Consume exactly the available prefix needed for the record and leave all subsequent body bytes pending.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures record_chunk_rule(pending, needed, result)))]
pub fn record_chunk(pending: usize, needed: usize) -> usize {
    if pending <= needed {
        pending
    } else {
        needed
    }
}

// Rule — The v1 event and run routes use the AGUI contract. All admitted v2 streams use the Responses contract.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures telemetry_contract_rule(version, agui, responses, result)))]
pub fn telemetry_contract<T>(version: &str, agui: T, responses: T) -> T {
    if version == "v1" {
        agui
    } else {
        responses
    }
}

use axum::{
    body::{Body, Bytes},
    http::{HeaderMap, HeaderName, HeaderValue, StatusCode},
    response::Response,
};
use futures_util::{stream, Stream, StreamExt, TryStreamExt};
use std::{future::Future, io};

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const HEADER: &str = "x-cma-read-admission";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const VERSION: &str = "1";

// Rule — The admitted peer response carries the exact wire marker for version one.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures acknowledgement_header_rule(result)))]
pub fn acknowledgement_header() -> (&'static str, &'static str) {
    (HEADER, VERSION)
}


// Rule — Keep every visible response header in original order with its complete value.
#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures visible_read_headers_rule(headers@, selected@)))]
pub fn visible_read_headers<'a>(headers: &[(&'a str, &'a [u8])]) -> Vec<(&'a str, &'a [u8])> {
    let mut output = Vec::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= headers.len(),
            visible_read_headers_rule(headers@.take(index as int), output@),
        decreases headers.len() - index,
    ))]
    while index < headers.len() {
        let header = headers[index];
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! {
            let ghost prior = headers@.take(index as int);
            let ghost selected = output@;
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(headers@.take(index as int + 1) =~= prior.push(header));
            prior.lemma_filter_push(header, visible_read_header_pred());
        }
        let visible = visible_read_field(header.0);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(visible_read_header_pred()(header) == visible);
        }
        if visible {
            output.push(header);
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(output@ == if visible { selected.push(header) } else { selected });
            assert(visible_read_headers_rule(headers@.take(index as int + 1), output@));
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(headers@.take(headers@.len() as int) =~= headers@);
    }
    output
}

#[cfg(test)]
const MAX_HEAD: usize = 64 * 1024;

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Head {
    status: u16,
    headers: Vec<(String, Vec<u8>)>,
}

// formal: core — Project the duplicate count and first value. | observation_admission::negotiated_read
pub fn requested(headers: &HeaderMap) -> bool {
    negotiated_read(
        headers.get_all(HEADER).iter().count(),
        headers.get(HEADER).and_then(|value| value.to_str().ok()),
    )
}

// formal: core — Bound the full raw header set, project the checked visible sequence, and bound the encoded head. | observation_admission::visible_read_headers
fn encode(response: &Response) -> Result<Bytes, io::Error> {
    let size = response
        .headers()
        .iter()
        .map(|(name, value)| name.as_str().len() + value.len())
        .sum::<usize>();
    if !head_limit(size) {
        return Err(io::Error::other("read relay head exceeds bound"));
    }
    let headers: Vec<_> = response
        .headers()
        .iter()
        .map(|(name, value)| (name.as_str(), value.as_bytes()))
        .collect();
    let head = serde_json::to_vec(&Head {
        status: response.status().as_u16(),
        headers: visible_read_headers(&headers)
            .into_iter()
            .map(|(name, value)| (name.to_owned(), value.to_vec()))
            .collect(),
    })?;
    if !head_limit(head.len()) {
        return Err(io::Error::other("read relay head exceeds bound"));
    }
    let mut record = Vec::with_capacity(4 + head.len());
    record.extend_from_slice(&(head.len() as u32).to_be_bytes());
    record.extend_from_slice(&head);
    Ok(record.into())
}

// formal: core — Publish the exact wire marker and defer event-stream admission to the body. | observation_admission::acknowledgement_header
pub fn acknowledge(
    drain: Option<tokio::sync::watch::Receiver<bool>>,
    response: impl Future<Output = Response> + Send + 'static,
) -> Response {
    // No detached task or prefetch queue. Dropping the peer body cancels cold
    // reconstruction and releases the enclosing relay permit and body budget.
    let admitted = admitted_record(drain, response);
    let body = stream::once(admitted).try_flatten();
    let mut response = Response::new(Body::from_stream(body));
    let (header, version) = acknowledgement_header();
    response
        .headers_mut()
        .insert(header, HeaderValue::from_static(version));
    response
}

// formal: core — Keep the drain observer only for a successful event stream and emit the admitted head first. | observation_admission::event_mime
async fn admitted_record(
    drain: Option<tokio::sync::watch::Receiver<bool>>,
    response: impl Future<Output = Response> + Send + 'static,
) -> io::Result<impl Stream<Item = io::Result<Bytes>>> {
    let response = response.await;
    let head = encode(&response)?;
    // The envelope hides the event stream from the generation gate. Finish
    // admission and send its actual head before stopping observation.
    let drain = if drain.is_some() && is_event_stream(&response) {
        drain
    } else {
        None
    };
    Ok(stream::once(async move { Ok(head) }).chain(
        response
            .into_body()
            .into_data_stream()
            .take_until(async move {
                let Some(mut drain) = drain else {
                    return std::future::pending().await;
                };
                let _ = drain.wait_for(|draining| *draining).await;
            })
            .map_err(io::Error::other),
    ))
}

// formal: core — Read stream chunks into exactly one record without discarding the pending tail. | observation_admission::record_chunk
async fn take<S, E>(stream: &mut S, pending: &mut Bytes, length: usize) -> Result<Vec<u8>, ()>
where
    S: Stream<Item = Result<Bytes, E>> + Unpin,
{
    let mut bytes = Vec::with_capacity(length);
    while bytes.len() < length {
        if pending.is_empty() {
            *pending = stream.next().await.ok_or(())?.map_err(|_| ())?;
        }
        let count = record_chunk(pending.len(), length - bytes.len());
        bytes.extend_from_slice(&pending.split_to(count));
    }
    Ok(bytes)
}

// formal: core — Decode the bounded JSON with serde_json, validate the HTTP status and append public fields in order. | observation_admission::record_limit
async fn decode<S, E>(mut stream: S) -> Result<Response, ()>
where
    S: Stream<Item = Result<Bytes, E>> + Send + Unpin + 'static,
    E: std::error::Error + Send + Sync + 'static,
{
    let mut pending = Bytes::new();
    let length = take(&mut stream, &mut pending, 4).await?;
    let length = u32::from_be_bytes(length.try_into().map_err(|_| ())?) as usize;
    if !record_limit(length) {
        return Err(());
    }
    let head: Head =
        serde_json::from_slice(&take(&mut stream, &mut pending, length).await?).map_err(|_| ())?;
    let status = StatusCode::from_u16(head.status).map_err(|_| ())?;
    if !head_status(status.as_u16()) {
        return Err(());
    }
    let mut headers = HeaderMap::new();
    for (name, value) in head.headers {
        let name = HeaderName::from_bytes(name.as_bytes()).map_err(|_| ())?;
        let value = HeaderValue::from_bytes(&value).map_err(|_| ())?;
        if visible_read_field(name.as_str()) {
            headers.append(name, value);
        }
    }
    let body = stream::once(async move { Ok::<_, E>(pending) }).chain(stream);
    let mut response = Response::new(Body::from_stream(body));
    *response.status_mut() = status;
    *response.headers_mut() = headers;
    Ok(response)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContractKind {
    Agui,
    ResponsesV2,
}

// formal: core — Decode the peer response before attaching telemetry to a checked route. | observation_admission::observation_route
pub async fn response_for_path<T: Clone + Send + Sync + 'static>(
    peer_response: reqwest::Response,
    path: &str,
    contract: impl FnOnce(ContractKind) -> T,
) -> Result<Response, ()> {
    let decoded = response(peer_response).await?;
    Ok(attach_contract(decoded, path, contract))
}

// formal: core — Decode the media type with the HTTP library and pass its first token and literal status. | observation_admission::event_mime
fn is_event_stream(response: &Response) -> bool {
    let media = response
        .headers()
        .get(axum::http::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .map(|kind| kind.trim().to_ascii_lowercase());
    event_mime(response.status().as_u16(), media.as_deref())
}

// formal: core — Retain the literal path segments, including empty and extra segments, when binding telemetry. | observation_admission::observation_route
fn attach_contract<T: Clone + Send + Sync + 'static>(
    mut response: Response,
    path: &str,
    contract: impl FnOnce(ContractKind) -> T,
) -> Response {
    if !is_event_stream(&response) {
        return response;
    }
    let mut parts = path.splitn(6, '/');
    let first = parts.next().unwrap_or_default();
    let root = parts.next().unwrap_or_default();
    let version = parts.next().unwrap_or_default();
    let collection = parts.next().unwrap_or_default();
    if observation_route(first, root, version, collection, parts.next(), parts.next()) {
        let kind = telemetry_contract(version, ContractKind::Agui, ContractKind::ResponsesV2);
        response.extensions_mut().insert(contract(kind));
    }
    response
}

// formal: core — Negotiate only the versioned owner reply, retaining the unframed legacy stream otherwise. | observation_admission::peer_head
pub async fn response(response: reqwest::Response) -> Result<Response, ()> {
    let count = response.headers().get_all(HEADER).iter().count();
    let version = response
        .headers()
        .get(HEADER)
        .and_then(|value| value.to_str().ok());
    match peer_head(response.status().as_u16(), count, version) {
        PeerHead::Legacy => {}
        PeerHead::Decode => return decode(response.bytes_stream()).await,
        PeerHead::Refuse => return Err(()),
    }
    // Older peers do not negotiate the envelope. Preserve their exact public
    // response; their header wait remains subject to the admission deadline.
    let status = response.status();
    let headers = response.headers().clone();
    let mut response = Response::new(Body::from_stream(response.bytes_stream()));
    *response.status_mut() = status;
    for (name, value) in &headers {
        if visible_read_field(name.as_str()) {
            response.headers_mut().append(name, value.clone());
        }
    }
    Ok(response)
}

#[cfg(test)]
#[path = "observation_admission_tests.rs"]
mod tests;
