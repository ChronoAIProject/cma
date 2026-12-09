use super::*;

pub(super) async fn terminated_startup_owners(
    store: &MongoSandboxStore,
    scope: &WorkScope<'_>,
) -> Result<Vec<String>, SandboxStoreError> {
    use futures_util::TryStreamExt as _;
    use mongodb::options::{ReadConcern, ReadPreference};

    let buckets: Vec<i32> = scope.buckets.iter().copied().map(i32::from).collect();
    let owners = store
        .agents
        .distinct(
            "op_lease.owner_member",
            doc! {
                "shard_id": {"$in": buckets},
                "status": "starting",
                "op_lease.op_kind": "start_agent",
                "op_lease.owner_member": {
                    "$nin": [
                        scope.member_instance_id,
                        crate::store::agents::STARTUP_UNCLAIMED,
                    ]
                },
            },
        )
        .await
        .map_err(unavailable)?;
    let foreign: Vec<String> = owners
        .into_iter()
        .filter_map(|value| match value {
            Bson::String(member) if !member.is_empty() => Some(member),
            _ => None,
        })
        .collect();
    if foreign.is_empty() {
        return Ok(Vec::new());
    }
    let members = store
        .client
        .database(&store.agents.namespace().db)
        .collection::<Document>(crate::store::agent_ownership::MEMBERS);
    let mut termination = crate::store::agent_ownership::terminated_incarnation_filter();
    termination.insert("_id", doc! {"$in": foreign});
    let rows: Vec<Document> = members
        .find(termination)
        .projection(doc! {"_id": 1})
        .selection_criteria(ReadPreference::Primary.into())
        .read_concern(ReadConcern::majority())
        .await
        .map_err(unavailable)?
        .try_collect()
        .await
        .map_err(unavailable)?;
    Ok(rows
        .into_iter()
        .filter_map(|row| row.get_str("_id").ok().map(str::to_owned))
        .collect())
}
