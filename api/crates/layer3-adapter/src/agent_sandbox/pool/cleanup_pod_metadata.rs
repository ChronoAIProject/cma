//! Prove current Pod ownership at the storage release boundary.
use std::{collections::BTreeSet, time::Duration};

use futures_util::{future::try_join_all, pin_mut, TryStreamExt};
use kube::{
    api::{DynamicObject, WatchEvent, WatchParams},
    core::PartialObjectMeta,
    ResourceExt,
};

use super::{
    super::{model::dns_label, pods},
    api_error,
    association::{associated, owners, warm_pool_label_matches, PoolAssociation, CLAIM_UID_LABEL},
    cleanup::CleanupObservation,
    management::INVENTORY_DISCOVERY_CONCURRENCY,
    model, unavailable, AgentSandboxPools, NativePoolClaim, NativePoolCleanup, Result, API_VERSION,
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
                    if pod.namespace().as_deref() != Some(&self.config.namespace)
                        || pod.metadata.uid.as_deref().is_none_or(str::is_empty)
                        || pod.name_any().is_empty()
                    {
                        return Err(unavailable("incomplete Pod ownership metadata"));
                    }
                    if names.contains(pod.name_any().as_str())
                        || pod
                            .labels()
                            .get(pods::TRACKING_LABEL)
                            .is_some_and(|s| tracking.contains(s))
                        || pod.labels().get(CLAIM_UID_LABEL) == Some(&claim.uid)
                        || owners(&pod).iter().any(|o| {
                            o.uid == claim.uid
                                || o.kind == "SandboxClaim" && o.name == claim.name
                                || original.members.iter().any(|m| m.uid == o.uid)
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
                    if end
                        .metadata
                        .annotations
                        .get("k8s.io/initial-events-end")
                        .is_some_and(|v| v == "true")
                        && !end.metadata.resource_version.is_empty()
                        && end.metadata.resource_version != "0" =>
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
        let pool_match = associated(
            pod,
            &PoolAssociation {
                name: &pool.name,
                uid: &pool.uid,
                template_name: &pool.template_name,
                template_uid: &pool.template_uid,
                config_sha256: &pool.config_sha256,
            },
        )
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
                    .is_some_and(|s| hex(s, 48))
                    && pod
                        .labels()
                        .get(CLAIM_UID_LABEL)
                        .is_some_and(|uid| dns_label(uid));
                let foreign_pool = pod
                    .labels()
                    .get("cma/pool-config")
                    .filter(|s| hex(s, 52))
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
                if references.len() == 1
                    && owner.controller == Some(true)
                    && pod.name_any() == owner.name
                    && (foreign_cold || foreign_pool)
                {
                    continue;
                }
                return Err(uncertain());
            };
            if parent.namespace().as_deref() != Some(&self.config.namespace)
                || parent.name_any() != owner.name
                || parent.uid().as_deref() != Some(&owner.uid)
                || !matches!(owners(&parent), [o] if o.controller == Some(true) && o.api_version == API_VERSION
                    && matches!(o.kind.as_str(), "SandboxClaim" | "SandboxWarmPool") && dns_label(&o.uid) && dns_label(&o.name)
                    && o.name != claim.name && o.uid != claim.uid)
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

fn hex(value: &str, len: usize) -> bool {
    value.len() == len
        && value
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}
