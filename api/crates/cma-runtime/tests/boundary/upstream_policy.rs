use cma_runtime::upstream_policy::*;

#[test]
fn upstream_plan_distinguishes_eof_wait_refusal_and_exact_prefix() {
    assert_eq!(
        plan_upstream_chunk(b"", b"secret", true),
        UpstreamChunk::Finish
    );
    assert_eq!(
        plan_upstream_chunk(b"sec", b"secret", false),
        UpstreamChunk::AwaitMore
    );
    assert_eq!(
        plan_upstream_chunk(b"secret", b"secret", false),
        UpstreamChunk::Refuse
    );
    assert_eq!(
        plan_upstream_chunk(b"anything", b"secret", false),
        UpstreamChunk::Emit {
            prefix: b"any",
            remainder: b"thing"
        }
    );
    assert_eq!(
        plan_upstream_chunk(b"anything", b"secret", true),
        UpstreamChunk::Emit {
            prefix: b"anything",
            remainder: b""
        }
    );
}

#[test]
fn upstream_request_headers_omit_authority_and_force_identity_at_end() {
    let source = b"x-cma-github-source-authority";
    assert_eq!(
        plan_upstream_request_header(Some(source)),
        UpstreamRequestHeader::Omit
    );
    assert_eq!(
        plan_upstream_request_header(Some(b"authorization")),
        UpstreamRequestHeader::Omit
    );
    assert_eq!(
        plan_upstream_request_header(Some(b"accept-encoding")),
        UpstreamRequestHeader::Omit
    );
    assert_eq!(
        plan_upstream_request_header(Some(b"x-ordinary")),
        UpstreamRequestHeader::Copy
    );
    assert_eq!(
        plan_upstream_request_header(None),
        UpstreamRequestHeader::FinalEncoding {
            name: "accept-encoding",
            value: "identity"
        }
    );
}

#[test]
fn upstream_response_headers_do_not_forward_content_length_or_hop_fields() {
    assert!(!keep_upstream_response_header(b"content-length"));
    assert!(!keep_upstream_response_header(b"keep-alive"));
    assert!(!keep_upstream_response_header(b"connection"));
    assert!(keep_upstream_response_header(b"etag"));
}
