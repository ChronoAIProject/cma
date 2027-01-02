verus! {

pub open spec fn agent_observations_empty_result<D, T, S, U, A>(
    directory: Option<&D>, description: Option<&T>, source: Option<&S>, setup_preview: bool,
    usage: Option<&U>, task: Option<&A>, empty: bool,
) -> bool {
    empty <==> (directory is None && description is None && source is None && !setup_preview
        && usage is None && task is None)
}

}
