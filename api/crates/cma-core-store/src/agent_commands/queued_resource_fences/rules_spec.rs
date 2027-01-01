verus! {
    pub open spec fn queued_resource_fence_order<Update>(
        agent: Resource<'_>, parent: Resource<'_>, agent_update: Option<Update>,
        schema_version: i64, plan: [FenceStep<'_, Update>; 2],
    ) -> bool {
        let first = plan@[0];
        let last = plan@[1];
        &&& first.row is Agent
        &&& last.row is Sandbox
        &&& first.resource == agent
        &&& last.resource == parent
        &&& first.schema matches SchemaVersion::Either(versions)
            && versions@[0] == 1 && versions@[1] == 2
        &&& last.schema matches SchemaVersion::Exact(version) && version == schema_version
        &&& first.prepared_update == agent_update
        &&& last.prepared_update.is_none()
    }

    pub open spec fn queued_resource_fence_matches(matched: u64, proceed: bool) -> bool {
        proceed <==> (0 < matched < 2)
    }
}
