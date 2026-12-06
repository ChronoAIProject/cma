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
        let mut renewed = claim
            .lease
            .renew(now_ms)
            .unwrap_or_else(|| claim.lease.clone());
        if executing {
            // A takeover can already hold custody past the execution deadline.
            // Preserve that expiry and cap any Executing extension at the deadline.
            renewed.lease_until_ms = renewed
                .lease_until_ms
                .min(renewed.deadline_at_ms)
                .max(claim.lease.lease_until_ms);
        }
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
