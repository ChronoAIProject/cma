verus! {

pub(crate) open spec fn artifact_binding_fields(view: ArtifactBindingView<'_>)
    -> ((bool, Seq<char>), (Seq<char>, Seq<char>), (Seq<char>, Seq<char>),
        (Seq<char>, Seq<char>), (Seq<char>, Seq<char>))
{
    ((view.owner.0, view.owner.1@), (view.sandbox.0@, view.sandbox.1@),
        (view.workspace.0@, view.workspace.1@), (view.worktree.0@, view.worktree.1@),
        (view.agent.0@, view.agent.1@))
}

pub(crate) open spec fn artifact_binding_matches_result(
    stored: ArtifactBindingView<'_>, requested: ArtifactBindingView<'_>, result: bool,
) -> bool {
    result <==> artifact_binding_fields(stored) == artifact_binding_fields(requested)
}

pub(crate) enum ArtifactActorIdentity {
    Human(Seq<char>),
    Api(Seq<char>, Option<Seq<char>>),
    Trigger(Seq<char>, Seq<char>),
    Channel(Seq<Seq<char>>),
}

pub(crate) open spec fn artifact_actor_identity(view: ArtifactActorView<'_>) -> ArtifactActorIdentity {
    match view {
        ArtifactActorView::Human(subject) => ArtifactActorIdentity::Human(subject@),
        ArtifactActorView::Api(subject, delegation) =>
            ArtifactActorIdentity::Api(subject@, match delegation { Some(id) => Some(id@), None => None }),
        ArtifactActorView::Trigger(subject, launch) => ArtifactActorIdentity::Trigger(subject@, launch@),
        ArtifactActorView::Channel(fields) => ArtifactActorIdentity::Channel(
            seq![fields@[0]@, fields@[1]@, fields@[2]@, fields@[3]@, fields@[4]@]),
    }
}

pub(crate) open spec fn artifact_actor_matches_result(
    stored: ArtifactActorView<'_>, requested: ArtifactActorView<'_>, result: bool,
) -> bool {
    result <==> artifact_actor_identity(stored) == artifact_actor_identity(requested)
}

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

pub(crate) open spec fn artifact_replay_observation_result(
    retained: ArtifactReplayObservation<'_>, requested: ArtifactReplayObservation<'_>,
    result: Result<(), DocumentError>,
) -> bool {
    artifact_replay_result(retained.fields, requested.fields,
        artifact_binding_fields(retained.binding) == artifact_binding_fields(requested.binding),
        artifact_actor_identity(retained.actor) == artifact_actor_identity(requested.actor), result)
}

pub(crate) open spec fn bound_artifact_lookup_result(
    actual_id: &str, requested_id: &str,
    retained: ArtifactBindingView<'_>, requested: ArtifactBindingView<'_>,
    result: Result<(), DocumentError>,
) -> bool {
    artifact_lookup_result(actual_id, requested_id,
        artifact_binding_fields(retained) == artifact_binding_fields(requested), result)
}

pub(crate) open spec fn bound_artifact_page_row_result(
    id: &str, previous: Option<&str>,
    retained: ArtifactBindingView<'_>, requested: ArtifactBindingView<'_>,
    result: Result<&str, DocumentError>,
) -> bool {
    let acceptance = match result { Ok(_) => Ok(()), Err(error) => Err(error) };
    &&& artifact_page_row_result(id, previous,
        artifact_binding_fields(retained) == artifact_binding_fields(requested), acceptance)
    &&& (result is Ok ==> result->Ok_0@ == id@)
}

}
