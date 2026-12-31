verus! {

pub open spec fn artifact_replay_result(
    retained: ArtifactReplayFields<'_>,
    requested: ArtifactReplayFields<'_>,
    same_binding: bool,
    same_actor: bool,
    result: Result<(), DocumentError>,
) -> bool {
    let retained_identity = (retained.id@, retained.name@, retained.media_type@, retained.content_base64@);
    let requested_identity = (requested.id@, requested.name@, requested.media_type@, requested.content_base64@);
    let matches_request = same_binding && same_actor && retained_identity == requested_identity;
    result == if matches_request { Ok(()) } else { Err(DocumentError::IdempotencyConflict) }
}

pub open spec fn artifact_lookup_result(
    actual_id: &str,
    requested_id: &str,
    same_binding: bool,
    result: Result<(), DocumentError>,
) -> bool {
    let matches_request = same_binding && actual_id@ == requested_id@;
    result == if matches_request { Ok(()) } else { Err(DocumentError::Corrupt) }
}

pub open spec fn artifact_page_row_result(
    id: &str,
    previous: Option<&str>,
    same_binding: bool,
    result: Result<(), DocumentError>,
) -> bool {
    let advances = previous is None || crate::rules::after_cursor_result(
        vstd::utf8::encode_utf8(id@),
        vstd::utf8::encode_utf8(previous->Some_0@),
        true,
    );
    result == if same_binding && advances { Ok(()) } else { Err(DocumentError::Corrupt) }
}

}
