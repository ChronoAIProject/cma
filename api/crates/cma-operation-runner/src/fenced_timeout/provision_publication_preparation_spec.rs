verus! {

pub open spec fn provision_publication_preparation_result<Time, Workspace, Roster, Error>(
    observed: ColdPublicationObservation<Time, Workspace, Roster, Error>,
    action: ColdPublicationPreparation<Time, Workspace, Roster, Error>,
) -> bool {
    use ColdPublicationObservation as Observation;
    use ColdPublicationPreparation as Action;
    match action {
        Action::BuildWorkspace(at) => observed == Observation::Time(Ok(at)),
        Action::BuildRoster(at, workspace) => observed == Observation::Workspace(at, Ok(workspace)),
        Action::Commit(at, workspace, roster) => observed == Observation::Roster(at, workspace, Ok(roster)),
        Action::Refuse(error) => observed == Observation::Time(Err(error))
            || (observed matches Observation::Workspace(_, Err(original)) && original == error)
            || (observed matches Observation::Roster(_, _, Err(original)) && original == error),
    }
}

}
