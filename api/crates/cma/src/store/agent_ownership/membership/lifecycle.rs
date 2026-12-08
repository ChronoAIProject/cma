use super::*;
use layer2_core::sandbox::lifecycle::OpExecPhase;

pub(in super::super) fn lifecycle_coll(resource: LifecycleResource) -> &'static str {
    match resource {
        LifecycleResource::Sandbox => super::super::super::sandbox_mongo::SANDBOXES,
        LifecycleResource::Workspace => super::super::super::sandbox_mongo::WORKSPACES,
        LifecycleResource::Agent => super::super::super::sandbox_mongo::AGENTS,
        LifecycleResource::Outbox => "outbox_debts",
    }
}

pub(in super::super) type LifecycleRenewalSets<'a> = std::collections::BTreeMap<
    LifecycleResource,
    Vec<(&'a LifecycleLeaseClaim, LifecycleLeaseClaim)>,
>;

pub(in super::super) fn lifecycle_renewal_sets<'a>(
    member: &str,
    claims: &'a [LifecycleLeaseClaim],
    now_ms: i64,
) -> Result<LifecycleRenewalSets<'a>, OwnershipError> {
    let mut grouped = std::collections::BTreeMap::new();
    let mut ids = std::collections::BTreeSet::new();
    for claim in claims {
        if claim.resource_id.is_empty()
            || claim.lease.owner_member != member
            || !ids.insert((claim.resource, claim.resource_id.as_str()))
        {
            return Err(invalid(
                "expected one exact lifecycle claim per resource of the serving member",
            ));
        }
        let executing = claim.lease.phase == OpExecPhase::Executing;
        if now_ms >= claim.lease.lease_until_ms
            || (executing && now_ms >= claim.lease.deadline_at_ms)
        {
            continue;
        }
        let renewed = claim
            .lease
            .renew(now_ms)
            .unwrap_or_else(|| claim.lease.clone());
        grouped
            .entry(claim.resource)
            .or_insert_with(Vec::new)
            .push((
                claim,
                LifecycleLeaseClaim {
                    lease: renewed,
                    ..claim.clone()
                },
            ));
    }
    Ok(grouped)
}

pub(super) async fn supersede_prior_incarnation(
    store: &MongoAgentOwnership,
    member_id: &str,
    pod_uid: &str,
    prior_id: &str,
    prior_incarnation: &str,
    now_ms: i64,
) -> Result<bool, OwnershipError> {
    let deadline = Instant::now() + Duration::from_millis(STORE_DEADLINE_MS);
    let mut attempt = 0usize;
    loop {
        if timeout_at(deadline, crate::store::contention::backoff(attempt))
            .await
            .is_err()
            || Instant::now() >= deadline
        {
            return Err(unavailable("prior member supersession timed out"));
        }
        let permit = store
            .admit_member_write(prior_id, deadline, "register_expire_prior")
            .await
            .map_err(unavailable)?;
        let mut session = timeout_at(deadline, store.client.start_session())
            .await
            .map_err(unavailable)?
            .map_err(unavailable)?;
        let admission = permit.map(|p| AdmittedTransaction::new(p, &session));
        let mut superseded_prior = false;
        let step = with_member_permit(admission, async {
            let trace = MemberWrite::start(
                "register_expire_prior",
                prior_id,
                None,
                None,
                Some(session.id()),
            );
            let superseded = trace
                .observe(
                    store
                        .members
                        .update_one(
                            doc! {
                                "_id": prior_id,
                                "pod_uid": pod_uid,
                                "container_incarnation": prior_incarnation,
                                "terminated_by_incarnation": { "$exists": false },
                            },
                            doc! {
                                "$set": {
                                    "expires_at": mongodb::bson::DateTime::from_millis(
                                        now_ms.saturating_sub(1),
                                    ),
                                    "draining": true,
                                    "terminated_by_incarnation": member_id,
                                }
                            },
                        )
                        .session(&mut session),
                )
                .await?;
            superseded_prior = superseded.modified_count == 1;
            Ok::<(), Error>(())
        })
        .await;
        match step {
            Ok(()) => return Ok(superseded_prior),
            Err(error) if crate::store::driver_code(&error) == Some(112) => attempt += 1,
            Err(error) => return Err(unavailable(error)),
        }
    }
}
