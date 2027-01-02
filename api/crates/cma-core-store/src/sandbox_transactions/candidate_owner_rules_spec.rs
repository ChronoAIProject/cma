verus! {

/// The stored fields that the read of the holders compares.
pub ghost struct HolderRow {
    pub shard: u16,
    pub status: Seq<char>,
    pub phase: Seq<char>,
    pub holder: Seq<char>,
    pub until_ms: int,
}

/// The row that the server selects with these terms.
pub open spec fn holder_selected(asked: ForeignHolders<'_>, row: HolderRow) -> bool {
    &&& asked.shards@.contains(row.shard)
    &&& (row.status == asked.statuses.0@ || row.status == asked.statuses.1@ || row.status == asked.statuses.2@ || row.status == asked.statuses.3@)
    &&& (row.phase == asked.phases.0@ || row.phase == asked.phases.1@)
    &&& row.holder != asked.not_member@ && asked.live_after_ms < row.until_ms
}

pub open spec fn foreign_holders_rule(shards: &[u16], member: &str, now_ms: i64, asked: Option<ForeignHolders<'_>>) -> bool {
    match asked {
        None => shards@.len() == 0,
        Some(asked) => shards@.len() > 0 && forall |row: HolderRow| #[trigger] holder_selected(asked, row) <==> {
            &&& shards@.contains(row.shard)
            &&& (row.status == "provisioning"@ || row.status == "pausing"@ || row.status == "reviving"@ || row.status == "rotating"@)
            &&& (row.phase == "executing"@ || row.phase == "fencing_rollback"@)
            &&& row.holder != member@ && now_ms < row.until_ms
        },
    }
}

pub open spec fn ended_members_rule<M>(members: &[M], asked: Option<EndedMembers<'_, M>>) -> bool {
    match asked {
        None => members@.len() == 0,
        Some(asked) => {
            &&& members@.len() > 0 && asked.members@ == members@
            &&& asked.ended_by@ == "terminated_by_incarnation"@ && asked.text_type@ == "string"@ && asked.expired@ == "expires_at"@
        },
    }
}

} // verus!
