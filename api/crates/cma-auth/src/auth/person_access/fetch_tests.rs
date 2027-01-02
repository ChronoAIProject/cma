use super::*;

#[tokio::test]
async fn a_refused_header_or_chunk_stops_before_the_next_read() {
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };
    for (linked, content_type, expected) in [
        (true, None, 0),
        (false, None, 2),
        (false, Some(&b"application/json"[..]), 2),
        (false, Some(&b" \tMuLtIpArT/mixed"[..]), 0),
        (false, Some(&b"\x80"[..]), 0),
    ] {
        let reads = Arc::new(AtomicUsize::new(0));
        let count = reads.clone();
        let body = reqwest::Body::wrap_stream(futures_util::stream::iter(
            [vec![b'{'; LIMIT], vec![b'}'], vec![b' ']]
                .into_iter()
                .map(move |bytes| {
                    count.fetch_add(1, Ordering::SeqCst);
                    Ok::<_, std::io::Error>(bytes)
                }),
        ));
        let mut reply = axum::http::Response::new(body);
        if let Some(value) = content_type {
            reply.headers_mut().insert(
                header::CONTENT_TYPE,
                header::HeaderValue::from_bytes(value).unwrap(),
            );
        }
        if linked {
            reply
                .headers_mut()
                .insert(header::LINK, header::HeaderValue::from_static("<next>"));
        }
        assert!(matches!(bounded(reply.into()).await, Ok(None)));
        assert_eq!(reads.load(Ordering::SeqCst), expected);
    }
}

#[test]
fn binding_decodes_stop_before_the_next_effect() {
    let decode = |body: serde_json::Value| {
        decode_binding(
            body.to_string().as_bytes(),
            SecretValue::new("proof".into()),
            "mark".into(),
        )
    };
    let mut body = serde_json::json!({
        "binding_id":"..", "access_token":17, "expires_in":60, "token_type":"bEaReR",
        "scope":"openid email roles proxy profile", "services":[" service "], "limited":false,
    });
    assert!(decode(body.clone()).is_none());
    body["binding_id"] = "opaque".into();
    let (reply, returned) = decode(body.clone()).unwrap();
    assert!(reply.access.is_none());
    assert_eq!(returned.unwrap().binding_id.expose(), "opaque");
    body["access_token"] = "token".into();
    let (reply, returned) = decode(body.clone()).unwrap();
    assert!(returned.is_none());
    let access = reply.access.unwrap();
    assert_eq!(access.handle.binding_id.expose(), "opaque");
    assert_eq!(access.mark, "mark");
    assert_eq!(access.tokens.access_token.expose(), "token");
    for (field, invalid) in [
        (
            "scope",
            serde_json::json!("openid  email roles proxy profile"),
        ),
        ("scope", serde_json::json!("openid email roles proxy proxy")),
        ("services", serde_json::json!(["service", "\u{2003}"])),
        ("token_type", serde_json::json!("Bearer ")),
    ] {
        let mut malformed = body.clone();
        malformed[field] = invalid;
        let (reply, returned) = decode(malformed).unwrap();
        assert!(reply.access.is_none());
        assert_eq!(returned.unwrap().binding_id.expose(), "opaque");
    }
}
