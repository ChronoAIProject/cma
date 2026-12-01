use axum::{
    body::{to_bytes, Body},
    http::{header, HeaderValue, Method, Request, StatusCode},
    middleware::{from_fn, Next},
    response::Response,
    Router,
};

pub(super) fn router() -> Router {
    crate::rest::router().layer(from_fn(middleware))
}

/// Simulates an upstream compression proxy (RFC 9110 §8.8.3.2): gzips `200 OK`
/// responses when `Accept-Encoding: gzip` is present and weakens strong ETags
/// (`"..."` -> `W/"..."`), while leaving `304 Not Modified` bodyless.
async fn middleware(req: Request<Body>, next: Next) -> Response {
    let accepts_gzip = req
        .headers()
        .get_all(header::ACCEPT_ENCODING)
        .iter()
        .any(|value| {
            value.to_str().is_ok_and(|value| {
                value.split(',').any(|encoding| {
                    encoding
                        .split(';')
                        .next()
                        .is_some_and(|name| name.trim().eq_ignore_ascii_case("gzip"))
                })
            })
        });
    let is_head = req.method() == Method::HEAD;
    let mut response = next.run(req).await;
    if !accepts_gzip {
        return response;
    }
    response
        .headers_mut()
        .insert(header::VARY, HeaderValue::from_static("accept-encoding"));
    if response.status() != StatusCode::OK {
        return response;
    }
    if let Some(weak_etag) = response
        .headers()
        .get(header::ETAG)
        .and_then(|value| value.to_str().ok())
        .filter(|value| !value.starts_with("W/"))
        .map(|value| HeaderValue::from_str(&format!("W/{value}")).unwrap())
    {
        response.headers_mut().insert(header::ETAG, weak_etag);
    }
    response
        .headers_mut()
        .insert(header::CONTENT_ENCODING, HeaderValue::from_static("gzip"));
    if is_head {
        return response;
    }
    let (mut parts, body) = response.into_parts();
    parts.headers.remove(header::CONTENT_LENGTH);
    let plain = to_bytes(body, usize::MAX).await.unwrap();
    Response::from_parts(parts, Body::from(encode_stored(&plain)))
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb8_8320 & (crc & 1).wrapping_neg());
        }
    }
    !crc
}

/// Encodes `plain` as an RFC 1952 gzip member using RFC 1951 stored blocks.
fn encode_stored(plain: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(plain.len() + 64);
    out.extend_from_slice(&[0x1f, 0x8b, 0x08, 0x00, 0, 0, 0, 0, 0x00, 0xff]);
    let chunks: Vec<&[u8]> = if plain.is_empty() {
        vec![&[]]
    } else {
        plain.chunks(u16::MAX as usize).collect()
    };
    for (index, chunk) in chunks.iter().enumerate() {
        let len = u16::try_from(chunk.len()).unwrap();
        out.push(u8::from(index + 1 == chunks.len()));
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&(!len).to_le_bytes());
        out.extend_from_slice(chunk);
    }
    out.extend_from_slice(&crc32(plain).to_le_bytes());
    out.extend_from_slice(&(plain.len() as u32).to_le_bytes());
    out
}

pub(super) fn decode_stored(encoded: &[u8]) -> Vec<u8> {
    assert!(encoded.len() >= 18 && encoded[..3] == [0x1f, 0x8b, 0x08]);
    let mut pos = 10;
    let mut out = Vec::new();
    loop {
        let bfinal = encoded[pos];
        assert!(bfinal == 0 || bfinal == 1);
        let len = u16::from_le_bytes([encoded[pos + 1], encoded[pos + 2]]);
        let nlen = u16::from_le_bytes([encoded[pos + 3], encoded[pos + 4]]);
        assert_eq!(len, !nlen);
        pos += 5;
        out.extend_from_slice(&encoded[pos..pos + usize::from(len)]);
        pos += usize::from(len);
        if bfinal == 1 {
            break;
        }
    }
    assert_eq!(pos + 8, encoded.len());
    assert_eq!(
        crc32(&out),
        u32::from_le_bytes(encoded[pos..pos + 4].try_into().unwrap())
    );
    assert_eq!(
        out.len() as u32,
        u32::from_le_bytes(encoded[pos + 4..pos + 8].try_into().unwrap())
    );
    out
}
