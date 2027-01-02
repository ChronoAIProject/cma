use cma_operation_runner::fenced_timeout::provision_publication_preparation::{
    provision_publication_preparation, ColdPublicationObservation as Observation,
    ColdPublicationPreparation as Action,
};
use vstd::prelude::*;

verus! {

pub fn check_provision_publication_preparation(at: u64, workspace: u32, roster: u16, error: u8) {
    let time = provision_publication_preparation::<u64, u32, u16, u8>(Observation::Time(Ok(at)));
    let parent = provision_publication_preparation::<u64, u32, u16, u8>(Observation::Workspace(at, Ok(workspace)));
    let joined = provision_publication_preparation::<u64, u32, u16, u8>(Observation::Roster(at, workspace, Ok(roster)));
    let bad_time = provision_publication_preparation::<u64, u32, u16, u8>(Observation::Time(Err(error)));
    let bad_workspace = provision_publication_preparation::<u64, u32, u16, u8>(Observation::Workspace(at, Err(error)));
    let bad_roster = provision_publication_preparation::<u64, u32, u16, u8>(Observation::Roster(at, workspace, Err(error)));
    assert(time == Action::BuildWorkspace(at) && parent == Action::BuildRoster(at, workspace) && joined == Action::Commit(at, workspace, roster) && bad_time == Action::Refuse(error) && bad_workspace == Action::Refuse(error) && bad_roster == Action::Refuse(error)); // checks provision_publication_preparation_result with provision_publication_preparation_client::check_provision_publication_preparation in fenced_timeout::provision_publication_preparation::cold_publication_preparation_preserves_the_original_inputs_and_first_error
}

}
