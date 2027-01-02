use super::*;

#[tokio::test]
async fn a_refused_header_or_chunk_stops_before_the_next_read() {
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };
    for (linked, expected) in [(true, 0), (false, 2)] {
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
        if linked {
            reply
                .headers_mut()
                .insert(header::LINK, header::HeaderValue::from_static("<next>"));
        }
        assert!(matches!(bounded(reply.into()).await, Ok(None)));
        assert_eq!(reads.load(Ordering::SeqCst), expected);
    }
}
