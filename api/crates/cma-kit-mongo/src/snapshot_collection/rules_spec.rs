verus! {
    pub open spec fn snapshot_collection_action_rule(
        snapshot: bool,
        action: SnapshotCollectionAction,
    ) -> bool {
        match action {
            SnapshotCollectionAction::UseSnapshotReadConcern => snapshot,
            SnapshotCollectionAction::CloneSource => !snapshot,
        }
    }
}
