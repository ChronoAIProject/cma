use axum::body::Bytes;
pub(crate) use cma_runtime::enforcement::response_contains as contains;
use cma_runtime::upstream_policy::{plan_upstream_chunk, UpstreamChunk};
use futures_util::{Stream, StreamExt as _};

struct Guard<S> {
    stream: S,
    credential: Vec<u8>,
    pending: Vec<u8>,
    ended: bool,
}

// formal: blocked — futures_util::Stream and axum::body::Bytes poll upstream and apply upstream_policy::plan_upstream_chunk. | upstream_policy::upstream_plan_distinguishes_eof_wait_refusal_and_exact_prefix
pub(crate) fn guarded<S>(
    stream: S,
    credential: Vec<u8>,
) -> impl Stream<Item = Result<Bytes, std::io::Error>>
where
    S: Stream<Item = Result<Bytes, reqwest::Error>> + Unpin,
{
    futures_util::stream::try_unfold(
        Guard {
            stream,
            credential,
            pending: Vec::new(),
            ended: false,
        },
        |mut state| async move {
            loop {
                if !state.ended {
                    match state.stream.next().await {
                        Some(Ok(chunk)) => state.pending.extend_from_slice(&chunk),
                        Some(Err(error)) => {
                            return Err(std::io::Error::other(format!(
                                "upstream response stream failed: {error}"
                            )));
                        }
                        None => state.ended = true,
                    }
                }
                let emit = match plan_upstream_chunk(&state.pending, &state.credential, state.ended)
                {
                    UpstreamChunk::Refuse => return Err(reflection()),
                    UpstreamChunk::Finish => return Ok(None),
                    UpstreamChunk::AwaitMore => continue,
                    UpstreamChunk::Emit { prefix, .. } => prefix.len(),
                };
                let rest = state.pending.split_off(emit);
                let bytes = std::mem::replace(&mut state.pending, rest);
                return Ok(Some((Bytes::from(bytes), state)));
            }
        },
    )
}

fn reflection() -> std::io::Error {
    tracing::error!("upstream response contained protected credential material");
    std::io::Error::other("upstream response was refused at the credential boundary")
}

#[cfg(test)]
mod tests {
    use futures_util::TryStreamExt as _;

    use super::*;

    #[tokio::test]
    async fn a_credential_split_across_chunks_is_never_emitted() {
        let source = futures_util::stream::iter([
            Ok::<_, reqwest::Error>(Bytes::from_static(b"before-sec")),
            Ok(Bytes::from_static(b"ret-after")),
        ]);
        let output = guarded(source, b"secret".to_vec());
        futures_util::pin_mut!(output);
        assert_eq!(
            output.try_next().await.unwrap().unwrap(),
            Bytes::from_static(b"befor")
        );
        assert_eq!(
            output.try_next().await.unwrap_err().to_string(),
            "upstream response was refused at the credential boundary"
        );
    }
}
