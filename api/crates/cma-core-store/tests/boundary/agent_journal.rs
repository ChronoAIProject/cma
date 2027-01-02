use cma_core_store::operation_rules::agent_journal_rules::agent_journal_observation;

#[test]
fn projects_each_marker_and_each_array_independently() {
    for position in 0..10 {
        let mut flags = [false; 10];
        flags[position] = true;
        let model = flags[..4].try_into().unwrap();
        let retained = flags[4..].try_into().unwrap();
        assert_eq!(
            agent_journal_observation(model, retained, Ok([Err(()), Ok(2)])),
            (flags, [None, Some(2)])
        );
    }
    let model = [false; 4];
    let retained = [false; 6];
    assert_eq!(
        agent_journal_observation(model, retained, Ok([Ok(0), Err(())])).1,
        [Some(0), None]
    );
    assert_eq!(
        agent_journal_observation(model, retained, Err(())).1,
        [None, None]
    );
}
