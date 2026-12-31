use cma_api_rest::attachment_upload_rules::{
    attachment_body_complete, attachment_chunk, attachment_declared_length, attachment_failure,
    attachment_header,
    attachment_media_type, attachment_request_metadata, attachment_upload_body,
    AttachmentBodyRefusal, AttachmentFailure, AttachmentLengthRefusal, AttachmentMetadataRefusal,
    AttachmentReply,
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

pub fn check_attachment_header(value: u8) {
    let duplicate = attachment_header(Some(value), true);
    assert(duplicate == Err(())); // checks attachment_header_rule with attachment_upload_client::check_attachment_header in agent_attachment_header_preserves_presence_and_refuses_repetition
    let single = attachment_header(Some(value), false);
    let absent = attachment_header::<u8>(None, false);
    assert(single == Ok(Some(value)) && absent == Ok(None));
}

pub fn check_attachment_declared_length() {
    let malformed = attachment_declared_length(8, Err(1u8));
    let exact = attachment_declared_length::<u8>(8, Ok(8));
    let above = attachment_declared_length::<u8>(8, Ok(9));
    assert(exact == Ok(8)); // checks attachment_declared_length_rule with attachment_upload_client::check_attachment_declared_length in agent_attachment_declared_length_preserves_parse_and_limit_refusals
    assert(malformed == Err(AttachmentLengthRefusal::Invalid)
        && above == Err(AttachmentLengthRefusal::TooLarge));
}

pub fn check_attachment_upload_body(body: u16, framing: u32) {
    let failed = attachment_upload_body::<u16, _, u8>(Ok(Err(framing)));
    assert(failed == Err(AttachmentBodyRefusal::Framing(framing))); // checks attachment_upload_body_rule with attachment_upload_client::check_attachment_upload_body in agent_attachment_upload_keeps_the_original_body_and_refusal
    let full = attachment_upload_body::<_, u32, u8>(Ok(Ok(body)));
    let timed_out = attachment_upload_body::<u16, u32, _>(Err(1u8));
    assert(full == Ok(body) && timed_out == Err(AttachmentBodyRefusal::TimedOut));
}

pub fn check_attachment_request_metadata(key: u16, query: u32, refusal: u8) {
    let rejected = attachment_request_metadata::<u16, u32, _, _>(Err(refusal), Err(9u8));
    assert(rejected == Err(AttachmentMetadataRefusal::Key(refusal))); // checks attachment_request_metadata_rule with attachment_upload_client::check_attachment_request_metadata in agent_attachment_metadata_prioritizes_the_original_key_refusal
    let invalid = attachment_request_metadata::<_, u32, u8, _>(Ok(key), Err(9u8));
    let ready = attachment_request_metadata::<_, _, u8, u8>(Ok(key), Ok(query));
    assert(invalid == Err(AttachmentMetadataRefusal::Query));
    assert(ready == Ok((key, query)));
}

pub fn check_attachment_media_type(media: &str) {
    let supplied = attachment_media_type(Some(media), false);
    assert(supplied == Some(media)); // checks attachment_media_type_rule with attachment_upload_client::check_attachment_media_type in agent_attachment_media_type_rejects_encoded_bodies
    let fallback = attachment_media_type(None, false);
    let encoded = attachment_media_type(Some(media), true);
    assert(fallback == Some("application/octet-stream") && encoded.is_none());
}

pub fn check_attachment_failure(access: u8, capacity: u16) {
    let access_reply = attachment_failure::<_, u16>(AttachmentFailure::Access(access));
    let capacity_reply = attachment_failure::<u8, _>(AttachmentFailure::Capacity(capacity));
    assert(access_reply == AttachmentReply::Access(access)); // checks attachment_failure_rule with attachment_upload_client::check_attachment_failure in agent_attachment_problem_keeps_exact_public_refusals
    assert(capacity_reply == AttachmentReply::Capacity(capacity));
    let refused = attachment_failure::<u8, u16>(AttachmentFailure::TooLarge);
    assert(refused == AttachmentReply::Problem(413, "attachment_too_large",
        "Each attachment may contain at most 20 MiB."));
}

}
