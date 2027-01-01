//! Observe current Pod ownership before releasing native Home storage.
use std::{collections::BTreeSet, time::Duration};

use cma_runtime_wire::agent_sandbox::model::dns_label;
use futures_util::{future::try_join_all, pin_mut, TryStreamExt};
use kube::{
    api::{DynamicObject, WatchEvent, WatchParams},
    core::PartialObjectMeta,
    Api, ResourceExt,
};

use super::{
    association::{associated, owners, warm_pool_label_matches, PoolAssociation, CLAIM_UID_LABEL},
    cleanup_inventory::CleanupInventoryError,
    cleanup_pod_metadata_policy::{
        cleanup_cold_orphan, cleanup_foreign_claim, cleanup_foreign_orphan,
        cleanup_has_bound_member, cleanup_has_pod_owner, cleanup_hex, cleanup_initial_bookmark,
        cleanup_parent_controller, cleanup_parent_matches, cleanup_parent_read_admitted,
        cleanup_pod_metadata_matches, cleanup_pod_pending, cleanup_prefix, cleanup_read_pod_parent,
        cleanup_requires_pod_parent, cleanup_warm_orphan,
    },
    metric_controller_policy::{controller_route, ControllerRoute},
};
use crate::agent_sandbox::pods;
use crate::runtime_dispatch_policy::contains_original_pod_owner;

pub const INVENTORY_DISCOVERY_CONCURRENCY: usize = 16;

pub struct CleanupPodMember<'a> {
    pub name: &'a str,
    pub uid: &'a str,
    pub home_recorded: bool,
}

pub struct CleanupPodClaim<'a> {
    pub name: &'a str,
    pub uid: &'a str,
    pub sandbox_name: Option<&'a str>,
    pub pool: PoolAssociation<'a>,
}

pub enum CleanupPodObservation {
    Pending(&'static str),
    Absent { pod_list_version: String },
}

pub struct CleanupPodWatch<'a> {
    pub pods: &'a Api<DynamicObject>,
    pub members: &'a Api<DynamicObject>,
    pub namespace: &'a str,
    pub pool_name: fn(&str) -> String,
}

impl CleanupPodWatch<'_> {
    // formal: blocked — Retain the missing-Claim refusal and the original total Watch budget. | Tokio timeout and Kubernetes Watch | No provider call without a Claim; preserve the original timeout classification for the whole observation. | cleanup_inventory_tests::unknown_claim_post_with_fifty_two_unrelated_pods_holds_without_inventory
    pub async fn observe<'a>(
        &self,
        claim: Option<CleanupPodClaim<'a>>,
        members: impl Iterator<Item = CleanupPodMember<'a>>,
    ) -> Result<CleanupPodObservation, CleanupInventoryError> {
        let Some(claim) = claim else {
            return Ok(CleanupPodObservation::Pending(
                "native Claim creation outcome is unknown",
            ));
        };
        tokio::time::timeout(Duration::from_secs(10), self.scan(claim, members))
            .await
            .map_err(|_| {
                CleanupInventoryError::Unavailable("native Pod ownership observation timed out")
            })?
    }

    // formal: blocked — Observe the complete initial Pod watch and check every foreign parent. | Kubernetes watch metadata, bounded streams and parent reads | Keep event limits, lazy refusal order, and the final checked batch before publishing the resource version. | cleanup_inventory_tests::cleanup_checks_foreign_parents_concurrently_before_accepting_the_bookmark
    async fn scan<'a>(
        &self,
        claim: CleanupPodClaim<'a>,
        members: impl Iterator<Item = CleanupPodMember<'a>>,
    ) -> Result<CleanupPodObservation, CleanupInventoryError> {
        let members: Vec<_> = members.collect();
        let names: BTreeSet<_> = std::iter::once(claim.name)
            .chain(claim.sandbox_name)
            .chain(members.iter().map(|member| member.name))
            .collect();
        let tracking: BTreeSet<_> = names.iter().map(|name| pods::name_hash(name)).collect();
        let member_homes: Vec<_> = members
            .iter()
            .map(|member| (member.name, member.home_recorded))
            .collect();
        let bound = cleanup_has_bound_member(claim.sandbox_name, &member_homes);
        let stream = self
            .pods
            .watch_metadata(&WatchParams::streaming_lists().timeout(10), "")
            .await
            .map_err(CleanupInventoryError::Provider)?;
        pin_mut!(stream);
        let mut parents = Vec::with_capacity(INVENTORY_DISCOVERY_CONCURRENCY);
        for _ in 0..=10_000 {
            let Some(event) = stream
                .try_next()
                .await
                .map_err(CleanupInventoryError::Provider)?
            else {
                break;
            };
            match event {
                WatchEvent::Added(pod) => {
                    if !cleanup_pod_metadata_matches(
                        pod.metadata.namespace.as_deref(),
                        self.namespace,
                        pod.metadata.uid.as_deref(),
                        &pod.name_any(),
                    ) {
                        return Err(CleanupInventoryError::Unavailable(
                            "incomplete Pod ownership metadata",
                        ));
                    }
                    let owner_observations: Vec<_> = owners(&pod)
                        .iter()
                        .map(|owner| {
                            (
                                owner.uid.as_str(),
                                owner.kind.as_str(),
                                owner.name.as_str(),
                                contains_original_pod_owner(
                                    members.iter().map(|member| member.uid),
                                    &owner.uid,
                                ),
                            )
                        })
                        .collect();
                    if cleanup_pod_pending(
                        names.contains(pod.name_any().as_str()),
                        pod.labels()
                            .get(pods::TRACKING_LABEL)
                            .is_some_and(|value| tracking.contains(value)),
                        pod.labels().get(CLAIM_UID_LABEL).map(String::as_str),
                        claim.uid,
                        cleanup_has_pod_owner(&owner_observations, claim.uid, claim.name),
                    ) {
                        return Ok(CleanupPodObservation::Pending(
                            "native member Pods remain present",
                        ));
                    }
                    parents.push(pod);
                    if parents.len() == INVENTORY_DISCOVERY_CONCURRENCY {
                        self.exclude_pod_parents(&parents, &claim, &names, bound)
                            .await?;
                        parents.clear();
                    }
                }
                WatchEvent::Bookmark(end)
                    if cleanup_initial_bookmark(
                        end.metadata
                            .annotations
                            .get("k8s.io/initial-events-end")
                            .map(String::as_str),
                        &end.metadata.resource_version,
                    ) =>
                {
                    // The bookmark completes the Pod snapshot. Every parent in
                    // its final partial batch must also be proven foreign.
                    self.exclude_pod_parents(&parents, &claim, &names, bound)
                        .await?;
                    return Ok(CleanupPodObservation::Absent {
                        pod_list_version: end.metadata.resource_version,
                    });
                }
                _ => break,
            }
        }
        Err(CleanupInventoryError::Unavailable(
            "incomplete initial Pod ownership watch",
        ))
    }

    // formal: blocked — Join every parent check in the original bounded batch. | Async provider futures | Only the complete success of all checks permits another Watch event or the terminal observation. | cleanup_inventory_tests::cleanup_checks_foreign_parents_concurrently_before_accepting_the_bookmark
    async fn exclude_pod_parents(
        &self,
        pods: &[PartialObjectMeta<DynamicObject>],
        claim: &CleanupPodClaim<'_>,
        names: &BTreeSet<&str>,
        bound: bool,
    ) -> Result<(), CleanupInventoryError> {
        try_join_all(
            pods.iter()
                .map(|pod| self.exclude_pod_parent(pod, claim, names, bound)),
        )
        .await?;
        Ok(())
    }

    // formal: blocked — Require exact foreign provenance for every applicable Pod owner. | Kubernetes owner metadata, direct provider GET and Wire name validation | Qualify the actual owner and parent evidence before treating a Pod as foreign. | cleanup_inventory_tests::unknown_pod_parent_requires_exact_foreign_uid_and_claim_ancestry
    async fn exclude_pod_parent(
        &self,
        pod: &PartialObjectMeta<DynamicObject>,
        claim: &CleanupPodClaim<'_>,
        names: &BTreeSet<&str>,
        bound: bool,
    ) -> Result<(), CleanupInventoryError> {
        let uncertain =
            || CleanupInventoryError::Unavailable("native Pod parent finality remains uncertain");
        let pool = &claim.pool;
        let pool_match = associated(pod, pool)
            || warm_pool_label_matches(pod, pool.name, &pods::name_hash(pool.name));
        let references = owners(pod);
        let mut has_parent = false;
        for owner in references {
            if !cleanup_read_pod_parent(&owner.kind, owner.api_version.as_bytes()) {
                continue;
            }
            has_parent = true;
            if !cleanup_parent_read_admitted(
                names.contains(owner.name.as_str()),
                dns_label(&owner.name),
                dns_label(&owner.uid),
            ) {
                return Err(uncertain());
            }
            let Some(parent) = self
                .members
                .get_metadata_opt(&owner.name)
                .await
                .map_err(CleanupInventoryError::Provider)?
            else {
                // Orphaned cold and warm Pods can retain affirmative foreign provenance.
                let foreign_cold = cleanup_cold_orphan(
                    owner.name.as_bytes(),
                    pod.labels()
                        .get(CLAIM_UID_LABEL)
                        .is_some_and(|uid| dns_label(uid)),
                );
                let foreign_pool = pod
                    .labels()
                    .get("cma/pool-config")
                    .filter(|s| cleanup_hex(s.as_bytes(), 52))
                    .is_some_and(|config| {
                        let prefix = format!("{}-", (self.pool_name)(config));
                        // Target names, UIDs and tracking hashes were ruled out
                        // above. A terminating sibling can outlive its Sandbox.
                        if !cleanup_prefix(owner.name.as_bytes(), prefix.as_bytes()) {
                            return false;
                        }
                        let suffix_valid = dns_label(&owner.name[prefix.len()..]);
                        let expected = if suffix_valid && pool_match && bound {
                            &pool.config_sha256[..52]
                        } else {
                            ""
                        };
                        cleanup_warm_orphan(
                            config,
                            expected,
                            pod.labels().get(pods::TRACKING_LABEL).map(String::as_str),
                            &pods::name_hash(&owner.name),
                            pool_match,
                            bound,
                            pod.metadata.deletion_timestamp.is_some(),
                            suffix_valid,
                        )
                    });
                if cleanup_foreign_orphan(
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
            if !cleanup_parent_matches(
                parent.metadata.namespace.as_deref(),
                self.namespace,
                &parent.name_any(),
                parent.metadata.uid.as_deref(),
                &owner.name,
                &owner.uid,
            ) {
                return Err(uncertain());
            }
            let references = owners(&parent);
            let Some(observed) = references.first() else {
                return Err(uncertain());
            };
            if !cleanup_parent_controller(
                references.len(),
                matches!(
                    controller_route(
                        references.len(),
                        observed.controller,
                        &observed.api_version,
                        &observed.kind,
                    ),
                    ControllerRoute::Claim | ControllerRoute::WarmPool
                ),
                dns_label(&observed.name),
                dns_label(&observed.uid),
                cleanup_foreign_claim(&observed.name, &observed.uid, claim.name, claim.uid),
            ) {
                return Err(uncertain());
            }
        }
        if cleanup_requires_pod_parent(has_parent, pool_match) {
            return Err(uncertain());
        }
        Ok(())
    }
}
