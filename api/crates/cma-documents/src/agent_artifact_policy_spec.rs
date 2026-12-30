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
    match result {
        Ok(()) => same_binding && same_actor && retained_identity == requested_identity,
        Err(error) => error == DocumentError::IdempotencyConflict
            && (!same_binding || !same_actor || retained_identity != requested_identity),
    }
}

pub open spec fn artifact_lookup_result(
    actual_id: &str,
    requested_id: &str,
    same_binding: bool,
    result: Result<(), DocumentError>,
) -> bool {
    match result {
        Ok(()) => same_binding && actual_id@ == requested_id@,
        Err(error) => error == DocumentError::Corrupt && (!same_binding || actual_id@ != requested_id@),
    }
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
