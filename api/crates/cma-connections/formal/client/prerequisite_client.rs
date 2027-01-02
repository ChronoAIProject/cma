use cma_connections::prerequisite_rules::{repository_probe, repository_probe_result};
use vstd::prelude::*;

verus! {

pub fn check_repository_probe(repository: u64, broker: u64) {
    let missing = repository_probe::<_, u64>(Some(repository), None);
    proof { reveal(repository_probe_result); }
    assert(missing is Err); // checks repository_probe_result with check_repository_probe in repository_probe_requires_a_broker_only_for_selected_repository
    let unselected = repository_probe::<u64, _>(None, Some(broker));
    let neither = repository_probe::<u64, u64>(None, None);
    assert(unselected == Ok(None) && neither == Ok(None));
    let selected = repository_probe(Some(repository), Some(broker));
    assert(selected == Ok(Some((repository, broker))));
}

}
