use crate::enforcement::same_bytes;

verus! {
    pub open spec fn retirement_snapshot_lineage_rule(
        snapshot: SnapshotLineage<'_>,
        sandbox: Seq<u8>,
        home: Option<&[u8]>,
        generation: u64,
        allowed: bool,
    ) -> bool {
        allowed <==> same_bytes(snapshot.sandbox@, sandbox)
            && home is Some && same_bytes(snapshot.home@, home.unwrap()@)
            && snapshot.generation == generation
    }
}
