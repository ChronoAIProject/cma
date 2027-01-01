use cma_core_store::checkpoint_publication_replay::{
    checkpoint_replay_action, CheckpointReplay, CheckpointReplayAction,
};

#[test]
fn capacity_reads_its_receipt_only_after_qualified_prefix() {
    let capacity = CheckpointReplay::Capacity {
        publication_checked: false,
    };
    let after_publication = CheckpointReplay::Capacity {
        publication_checked: true,
    };
    assert_eq!(
        checkpoint_replay_action(Some(&41), &43, capacity, PartialEq::eq, || {
            panic!("foreign checkpoint must not read the prefix")
        }),
        Ok::<_, u64>(CheckpointReplayAction::Refuse),
    );
    assert_eq!(
        checkpoint_replay_action(
            Some(&41),
            &41,
            CheckpointReplay::Publication,
            PartialEq::eq,
            || { panic!("publication must not read the capacity prefix") }
        ),
        Ok::<_, u64>(CheckpointReplayAction::ReadReceipt),
    );
    assert_eq!(
        checkpoint_replay_action(Some(&41), &41, capacity, PartialEq::eq, || Ok::<_, u64>(
            true
        )),
        Ok(CheckpointReplayAction::ReadReceipt),
    );
    assert_eq!(
        checkpoint_replay_action(Some(&41), &41, after_publication, PartialEq::eq, || Ok::<
            _,
            u64,
        >(
            true
        )),
        Ok(CheckpointReplayAction::Qualified),
    );
    assert_eq!(
        checkpoint_replay_action(Some(&41), &41, after_publication, PartialEq::eq, || Ok::<
            _,
            u64,
        >(
            false
        )),
        Ok(CheckpointReplayAction::Refuse),
    );
    assert_eq!(
        checkpoint_replay_action(Some(&41), &41, capacity, PartialEq::eq, || Err(23u64)),
        Err(23),
    );
}
