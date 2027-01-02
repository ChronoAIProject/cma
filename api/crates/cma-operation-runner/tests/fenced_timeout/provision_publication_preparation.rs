use cma_operation_runner::fenced_timeout::provision_publication_preparation::{
    provision_publication_preparation, ColdPublicationObservation as Observation,
    ColdPublicationPreparation as Action,
};

#[test]
fn cold_publication_preparation_preserves_the_original_inputs_and_first_error() {
    let at = String::from("first publication timestamp");
    let workspace = String::from("admitted Workspace");
    let roster = vec!["agent-b", "agent-a"];
    let prepare = provision_publication_preparation::<String, String, Vec<&str>, &str>;
    assert_eq!(
        prepare(Observation::Time(Ok(at.clone()))),
        Action::BuildWorkspace(at.clone())
    );
    assert_eq!(
        prepare(Observation::Workspace(at.clone(), Ok(workspace.clone()))),
        Action::BuildRoster(at.clone(), workspace.clone())
    );
    assert_eq!(
        prepare(Observation::Roster(
            at.clone(),
            workspace.clone(),
            Ok(roster.clone())
        )),
        Action::Commit(at.clone(), workspace.clone(), roster)
    );
    assert_eq!(
        prepare(Observation::Time(Err("clock"))),
        Action::Refuse("clock")
    );
    assert_eq!(
        prepare(Observation::Workspace(at.clone(), Err("workspace"))),
        Action::Refuse("workspace")
    );
    assert_eq!(
        prepare(Observation::Roster(at, workspace, Err("roster"))),
        Action::Refuse("roster")
    );
}
