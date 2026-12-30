//! Prove current Pod ownership at the storage release boundary.
use std::{collections::BTreeSet, time::Duration};

use futures_util::{future::try_join_all, pin_mut, TryStreamExt};
use kube::{
    api::{DynamicObject, WatchEvent, WatchParams},
    core::PartialObjectMeta,
    ResourceExt,
};

use crate::native_ownership::cleanup_watch::{
    cleanup_parent_anchor_matches, cleanup_parent_controller_is_foreign,
    cleanup_pod_metadata_complete, cleanup_pod_orphan_is_foreign, cleanup_pod_owner_matches,
    cleanup_provenance_hex, cleanup_watch_initial_end,
};
use crate::NativeOwnerReference;

use super::{
    super::{model::dns_label, pods},
    api_error,
    association::{associated, owners, warm_pool_label_matches, CLAIM_UID_LABEL},
    cleanup::CleanupObservation,
    management::INVENTORY_DISCOVERY_CONCURRENCY,
    model, unavailable, AgentSandboxPools, NativePoolClaim, NativePoolCleanup, Result,
};

impl AgentSandboxPools {
    pub(super) async fn observe_cleanup_pods(
        &self,
        original: &NativePoolCleanup,
    ) -> Result<CleanupObservation> {
        let Some(claim) = &original.claim else {
            return Ok(CleanupObservation::Pending(
                "native Claim creation outcome is unknown",
            ));
        };
        tokio::time::timeout(
            Duration::from_secs(10),
            self.scan_cleanup_pods(original, claim),
        )
        .await
        .map_err(|_| unavailable("native Pod ownership observation timed out"))?
    }

    async fn scan_cleanup_pods(
        &self,
        original: &NativePoolCleanup,
        claim: &NativePoolClaim,
    ) -> Result<CleanupObservation> {
        let names: BTreeSet<_> = std::iter::once(claim.name.as_str())
            .chain(claim.sandbox_name.as_deref())
            .chain(original.members.iter().map(|m| m.name.as_str()))
            .collect();
        let tracking: BTreeSet<_> = names.iter().map(|name| pods::name_hash(name)).collect();
        let bound = original.members.iter().any(|member| {
            claim.sandbox_name.as_ref() == Some(&member.name) && member.pvc_uid.is_some()
        });
        let stream = self
            .pods
            .watch_metadata(&WatchParams::streaming_lists().timeout(10), "")
            .await
            .map_err(api_error)?;
        pin_mut!(stream);
        let mut parents = Vec::with_capacity(INVENTORY_DISCOVERY_CONCURRENCY);
        for _ in 0..=10_000 {
            let Some(event) = stream.try_next().await.map_err(api_error)? else {
                break;
            };
            match event {
                WatchEvent::Added(pod) => {
                    let pod_name = pod.name_any();
                    if !cleanup_pod_metadata_complete(
                        pod.namespace().as_deref(),
                        &self.config.namespace,
                        pod.metadata.uid.as_deref(),
                        &pod_name,
                    ) {
                        return Err(unavailable("incomplete Pod ownership metadata"));
                    }
                    if names.contains(pod_name.as_str())
                        || pod
                            .labels()
                            .get(pods::TRACKING_LABEL)
                            .is_some_and(|s| tracking.contains(s))
                        || pod.labels().get(CLAIM_UID_LABEL) == Some(&claim.uid)
                        || owners(&pod).iter().any(|o| {
                            cleanup_pod_owner_matches(
                                &o.kind,
                                &o.name,
                                &o.uid,
                                &claim.name,
                                &claim.uid,
                                original.members.iter().any(|m| m.uid == o.uid),
                            )
                        })
                    {
                        return Ok(CleanupObservation::Pending(
                            "native member Pods remain present",
                        ));
                    }
                    parents.push(pod);
                    if parents.len() == INVENTORY_DISCOVERY_CONCURRENCY {
                        self.exclude_pod_parents(&parents, claim, &names, bound)
                            .await?;
                        parents.clear();
                    }
                }
                WatchEvent::Bookmark(end)
                    if cleanup_watch_initial_end(
                        end.metadata
                            .annotations
                            .get("k8s.io/initial-events-end")
                            .map(String::as_str),
                        &end.metadata.resource_version,
                    ) =>
                {
                    // The bookmark completes the Pod snapshot. Every parent in
                    // its final partial batch must also be proven foreign.
                    self.exclude_pod_parents(&parents, claim, &names, bound)
                        .await?;
                    return Ok(CleanupObservation::Absent {
                        pod_list_version: end.metadata.resource_version,
                    });
                }
                _ => break,
            }
        }
        Err(unavailable("incomplete initial Pod ownership watch"))
    }

    async fn exclude_pod_parents(
        &self,
        pods: &[PartialObjectMeta<DynamicObject>],
        claim: &NativePoolClaim,
        names: &BTreeSet<&str>,
        bound: bool,
    ) -> Result<()> {
        try_join_all(
            pods.iter()
                .map(|pod| self.exclude_pod_parent(pod, claim, names, bound)),
        )
        .await?;
        Ok(())
    }

    async fn exclude_pod_parent(
        &self,
        pod: &PartialObjectMeta<DynamicObject>,
        claim: &NativePoolClaim,
        names: &BTreeSet<&str>,
        bound: bool,
    ) -> Result<()> {
        let uncertain = || unavailable("native Pod parent finality remains uncertain");
        let pool = &claim.request.pool;
        let pool_match = associated(pod, pool)
            || warm_pool_label_matches(pod, &pool.name, &pods::name_hash(&pool.name));
        let references = owners(pod);
        let mut has_parent = false;
        for owner in references {
            if owner.kind != "Sandbox" || !owner.api_version.starts_with("agents.x-k8s.io/") {
                continue;
            }
            has_parent = true;
            if names.contains(owner.name.as_str())
                || !dns_label(&owner.name)
                || !dns_label(&owner.uid)
            {
                return Err(uncertain());
            }
            let Some(parent) = self
                .members
                .get_metadata_opt(&owner.name)
                .await
                .map_err(api_error)?
            else {
                // Orphaned cold and warm Pods can retain affirmative foreign provenance.
                let foreign_cold = owner
                    .name
                    .strip_prefix("cma-claim-")
                    .is_some_and(|s| cleanup_provenance_hex(s, 48))
                    && pod
                        .labels()
                        .get(CLAIM_UID_LABEL)
                        .is_some_and(|uid| dns_label(uid));
                let foreign_pool = pod
                    .labels()
                    .get("cma/pool-config")
                    .filter(|s| cleanup_provenance_hex(s, 52))
                    .is_some_and(|config| {
                        let prefix = format!("{}-", model::pool_name(config));
                        // Target names, UIDs and tracking hashes were ruled out
                        // above. A terminating sibling can outlive its Sandbox.
                        owner.name.strip_prefix(&prefix).is_some_and(dns_label)
                            && (!pool_match
                                || (bound
                                    && config == &pool.config_sha256[..52]
                                    && pod.metadata.deletion_timestamp.is_some()
                                    && pod.labels().get(pods::TRACKING_LABEL)
                                        == Some(&pods::name_hash(&owner.name))))
                    });
                if cleanup_pod_orphan_is_foreign(
                    references.len(),
                    owner.controller,
                    &pod.name_any(),
                    &owner.name,
                    foreign_cold,
                    foreign_pool,
                ) {
                    continue;
                }
                return Err(uncertain());
            };
            if !cleanup_parent_anchor_matches(
                parent.metadata.namespace.as_deref(),
                &parent.name_any(),
                parent.metadata.uid.as_deref(),
                &self.config.namespace,
                &owner.name,
                &owner.uid,
            ) {
                return Err(uncertain());
            }
            let (controller, valid_ids) = match owners(&parent) {
                [owner] => (
                    Some(NativeOwnerReference {
                        controller: owner.controller,
                        api_version: &owner.api_version,
                        kind: &owner.kind,
                        name: &owner.name,
                        uid: &owner.uid,
                    }),
                    dns_label(&owner.uid) && dns_label(&owner.name),
                ),
                _ => (None, false),
            };
            if !cleanup_parent_controller_is_foreign(controller, valid_ids, &claim.name, &claim.uid)
            {
                return Err(uncertain());
            }
        }
        if !has_parent && pool_match {
            return Err(uncertain());
        }
        Ok(())
    }
}
