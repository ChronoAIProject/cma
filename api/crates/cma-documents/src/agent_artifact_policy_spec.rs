verus! {

pub open spec fn artifact_owner_view_result(owner: &ResourceOwner, view: (bool, &str)) -> bool {
    &&& view.0 == (owner is Organization)
    &&& match owner {
        ResourceOwner::Person { subject } | ResourceOwner::Organization { subject } => view.1@ == subject.0@,
    }
}

pub open spec fn artifact_actor_view_result(actor: &ResourceActor, view: ArtifactActorView<'_>) -> bool {
    match (actor, view) {
        (ResourceActor::Human { subject }, ArtifactActorView::Human(text)) => text@ == subject.0@,
        (ResourceActor::Api { subject, delegation_id }, ArtifactActorView::Api(text, delegation)) => {
            &&& text@ == subject.0@
            &&& delegation.is_some() == delegation_id.is_some()
            &&& (delegation is Some ==> delegation->Some_0@ == delegation_id->Some_0@)
        },
        (ResourceActor::Trigger { subject, launch_id }, ArtifactActorView::Trigger(text, launch)) =>
            text@ == subject.0@ && launch@ == launch_id.0@,
        (ResourceActor::Channel { bridge_id, grant_id, platform, chat_id, sender_id }, ArtifactActorView::Channel(fields)) => {
            &&& fields@[0]@ == bridge_id@
            &&& fields@[1]@ == grant_id@
            &&& fields@[2]@ == platform@
            &&& fields@[3]@ == chat_id@
            &&& fields@[4]@ == sender_id@
        },
        _ => false,
    }
}

pub open spec fn artifact_audit_target_result(target: &ResourceTarget, view: Option<&str>) -> bool {
    match (target, view) {
        (ResourceTarget::Agent { agent_id }, Some(agent)) => agent@ == agent_id.0@,
        (_, None) => !(target is Agent),
        _ => false,
    }
}

pub open spec fn artifact_binding_fields(view: ArtifactBindingView<'_>)
    -> ((bool, Seq<char>), (Seq<char>, Seq<char>), (Seq<char>, Seq<char>),
        (Seq<char>, Seq<char>), (Seq<char>, Seq<char>))
{
    ((view.owner.0, view.owner.1@), (view.sandbox.0@, view.sandbox.1@),
        (view.workspace.0@, view.workspace.1@), (view.worktree.0@, view.worktree.1@),
        (view.agent.0@, view.agent.1@))
}

pub open spec fn artifact_binding_matches_result(
    stored: ArtifactBindingView<'_>, requested: ArtifactBindingView<'_>, result: bool,
) -> bool {
    result <==> artifact_binding_fields(stored) == artifact_binding_fields(requested)
}

pub enum ArtifactActorIdentity {
    Human(Seq<char>),
    Api(Seq<char>, Option<Seq<char>>),
    Trigger(Seq<char>, Seq<char>),
    Channel(Seq<Seq<char>>),
}

pub open spec fn artifact_actor_identity(view: ArtifactActorView<'_>) -> ArtifactActorIdentity {
    match view {
        ArtifactActorView::Human(subject) => ArtifactActorIdentity::Human(subject@),
        ArtifactActorView::Api(subject, delegation) =>
            ArtifactActorIdentity::Api(subject@, match delegation { Some(id) => Some(id@), None => None }),
        ArtifactActorView::Trigger(subject, launch) => ArtifactActorIdentity::Trigger(subject@, launch@),
        ArtifactActorView::Channel(fields) => ArtifactActorIdentity::Channel(
            seq![fields@[0]@, fields@[1]@, fields@[2]@, fields@[3]@, fields@[4]@]),
    }
}

pub open spec fn artifact_actor_matches_result(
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

pub open spec fn artifact_replay_observation_result(
    retained: ArtifactReplayObservation<'_>, requested: ArtifactReplayObservation<'_>,
    result: Result<(), DocumentError>,
) -> bool {
    artifact_replay_result(retained.fields, requested.fields,
        artifact_binding_fields(retained.binding) == artifact_binding_fields(requested.binding),
        artifact_actor_identity(retained.actor) == artifact_actor_identity(requested.actor), result)
}

pub open spec fn bound_artifact_lookup_result(
    actual_id: &str, requested_id: &str,
    retained: ArtifactBindingView<'_>, requested: ArtifactBindingView<'_>,
    result: Result<(), DocumentError>,
) -> bool {
    artifact_lookup_result(actual_id, requested_id,
        artifact_binding_fields(retained) == artifact_binding_fields(requested), result)
}

pub open spec fn bound_artifact_page_row_result(
    id: &str, previous: Option<&str>,
    retained: ArtifactBindingView<'_>, requested: ArtifactBindingView<'_>,
    result: Result<&str, DocumentError>,
) -> bool {
    let acceptance = match result { Ok(_) => Ok(()), Err(error) => Err(error) };
    &&& artifact_page_row_result(id, previous,
        artifact_binding_fields(retained) == artifact_binding_fields(requested), acceptance)
    &&& (result is Ok ==> result->Ok_0@ == id@)
}

pub open spec fn artifact_service_previous<'a>(
    rows: Seq<(&'a str, ArtifactBindingView<'a>)>, cursor: Option<&'a str>, index: int,
) -> Option<&'a str> {
    if index == 0 { cursor } else { Some(rows[index - 1].0) }
}

pub open spec fn artifact_service_scope<'a>(
    rows: Seq<(&'a str, ArtifactBindingView<'a>)>, cursor: Option<&'a str>,
    requested: ArtifactBindingView<'_>, index: int,
) -> bool {
    let (id, retained) = rows[index];
    artifact_page_row_result(
        id, artifact_service_previous(rows, cursor, index),
        artifact_binding_fields(retained) == artifact_binding_fields(requested), Ok(()),
    )
}

#[verifier::prophetic]
pub open spec fn artifact_service_prefix<'a, E, F: Fn(usize) -> Result<(), E>>(
    rows: Seq<(&'a str, ArtifactBindingView<'a>)>, cursor: Option<&'a str>,
    requested: ArtifactBindingView<'_>, validate: F, end: usize,
) -> bool {
    forall|i: usize| i < end ==>
        #[trigger] validate.ensures((i,), Ok(()))
        && artifact_service_scope(rows, cursor, requested, i as int)
}

#[verifier::prophetic]
pub open spec fn artifact_service_page_result<'a, E, F: Fn(usize) -> Result<(), E>>(
    rows: Seq<(&'a str, ArtifactBindingView<'a>)>, limit: usize, cursor: Option<&'a str>,
    requested: ArtifactBindingView<'_>, validate: F,
    result: Result<ArtifactPageSelection<'a>, ArtifactPageReadFailure<E>>,
) -> bool {
    if limit == 0 || rows.len() > limit as int + 1 {
        result == Err(ArtifactPageReadFailure::Corrupt)
    } else {
        match result {
            Ok(page) => {
                &&& artifact_service_prefix(rows, cursor, requested, validate, rows.len() as usize)
                &&& page.take as int == if rows.len() < limit { rows.len() as int } else { limit as int }
                &&& page.next == if rows.len() > limit { Some(rows[limit as int - 1].0) } else { None }
            }
            Err(ArtifactPageReadFailure::Corrupt) =>
                exists|i: usize| i < rows.len()
                    && artifact_service_prefix(rows, cursor, requested, validate, i)
                    && #[trigger] validate.ensures((i,), Ok(()))
                    && !artifact_service_scope(rows, cursor, requested, i as int),
            Err(ArtifactPageReadFailure::Validation(index, error)) =>
                index < rows.len()
                    && artifact_service_prefix(rows, cursor, requested, validate, index)
                    && validate.ensures((index,), Err(error)),
        }
    }
}

}
