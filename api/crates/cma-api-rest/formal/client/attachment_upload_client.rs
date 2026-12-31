use cma_api_rest::attachment_upload_rules::{
    attachment_body_complete, attachment_chunk,
};
use vstd::prelude::*;

verus! {

pub fn check_attachment_chunk() {
    let oversized = attachment_chunk(8, Some(3), 2, 7);
    assert(oversized is TooLarge); // checks attachment_chunk_rule with attachment_upload_client::check_attachment_chunk in agent_attachment_chunks_preserve_limit_precedence
    let declared = attachment_chunk(8, Some(3), 2, 2);
    let full = attachment_chunk(8, Some(8), 2, 6);
    let empty = attachment_chunk(8, Some(3), usize::MAX, 0);
    let overflow = attachment_chunk(usize::MAX, None, usize::MAX, 1);
    assert(declared is WrongLength && full is Accept && empty is Accept && overflow is TooLarge);
}

pub fn check_attachment_body_complete(received: usize) {
    let short = attachment_body_complete(Some(4), 3);
    assert(!short); // checks attachment_body_complete_rule with attachment_upload_client::check_attachment_body_complete in agent_attachment_body_requires_the_exact_declared_length
    let full = attachment_body_complete(Some(received), received);
    let unspecified = attachment_body_complete(None, received);
    let empty = attachment_body_complete(Some(0), 0);
    let unexpected = attachment_body_complete(Some(0), 1);
    assert(full && unspecified && empty && !unexpected);
}

}
