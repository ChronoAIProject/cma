//! Read the native Pod and PVC evidence used by cleanup and retirement.

use std::collections::BTreeSet;

use cma_runtime_wire::agent_sandbox::model::dns_label;
use k8s_openapi::api::core::v1::{PersistentVolumeClaim, Pod};
use kube::{api::DynamicObject, Api, ResourceExt};

use crate::runtime_dispatch_policy::contains_original_pod_owner;

use super::{
    association::owners,
    claim_inventory::PageCursor,
    claim_inventory_policy::InventoryPageError,
    cleanup_inventory_policy::{
        cleanup_absence_version, cleanup_member_identity, cleanup_namespace_matches,
        cleanup_owner_matches, cleanup_pod_present, cleanup_retirement_volume, cleanup_successor,
        RetirementVolume, SuccessorPod,
    },
};

pub enum CleanupInventoryError {
    Provider(kube::Error),
    Page(InventoryPageError),
    Rejected(&'static str),
    Unavailable(&'static str),
}

type Result<T> = std::result::Result<T, CleanupInventoryError>;

pub struct CleanupMember {
    pub name: String,
    pub uid: String,
    pub pvc_uid: Option<String>,
}

pub struct RetainedClaim<'a> {
    pub name: &'a str,
    pub uid: &'a str,
    pub sandbox_name: Option<&'a str>,
    pub native_home: bool,
}

pub struct RetainedHome<'a> {
    pub name: &'a str,
    pub uid: &'a str,
    pub native: bool,
}

// formal: blocked — A direct read may prove Pod absence only outside the original captured and owned identities. | Kube get_opt and metadata | Carry the original namespace, captured Pod UID, member owner UID and resource version through the checked decisions. | native_cleanup_inventory::cleanup_checks_captured_pod_before_absence
pub async fn pod_absence_version(
    pods: &Api<DynamicObject>,
    namespace: &str,
    name: &str,
    member_uid: &str,
    captured_uid: Option<&str>,
) -> Result<Option<String>> {
    let Some(pod) = pods
        .get_opt(name)
        .await
        .map_err(CleanupInventoryError::Provider)?
    else {
        return Ok(Some(cleanup_absence_version(None).to_owned()));
    };
    if !cleanup_namespace_matches(pod.metadata.namespace.as_deref(), namespace) {
        return Err(CleanupInventoryError::Rejected(
            "native Pod is outside its namespace",
        ));
    }
    let owned = contains_original_pod_owner(
        owners(&pod).iter().map(|owner| owner.uid.as_str()),
        member_uid,
    );
    if cleanup_pod_present(pod.metadata.uid.as_deref(), captured_uid, owned) {
        return Ok(None);
    }
    Ok(Some(
        cleanup_absence_version(pod.metadata.resource_version.as_deref()).to_owned(),
    ))
}

// formal: blocked — Read the exact named successor Pod and reject the original UID before returning it. | Kube get_opt, metadata and Pod decoding | Apply the checked successor rule to the real UID and owner membership after the namespace guard. | native_cleanup_inventory::cleanup_successor_requires_new_owned_pod
pub async fn member_successor_pod(
    pods: &Api<DynamicObject>,
    namespace: &str,
    name: &str,
    member_uid: &str,
    predecessor_uid: &str,
) -> Result<Pod> {
    let missing = || CleanupInventoryError::Unavailable("Revive successor Pod is absent");
    let pod = pods
        .get_opt(name)
        .await
        .map_err(CleanupInventoryError::Provider)?
        .ok_or_else(missing)?;
    if !cleanup_namespace_matches(pod.metadata.namespace.as_deref(), namespace) {
        return Err(CleanupInventoryError::Rejected(
            "native Pod is outside its namespace",
        ));
    }
    let owned = contains_original_pod_owner(
        owners(&pod).iter().map(|owner| owner.uid.as_str()),
        member_uid,
    );
    match cleanup_successor(pod.metadata.uid.as_deref(), predecessor_uid, owned) {
        SuccessorPod::Original => Err(CleanupInventoryError::Unavailable(
            "Revive predecessor Pod remains present",
        )),
        SuccessorPod::Unowned => Err(missing()),
        SuccessorPod::Successor => pod
            .try_parse()
            .map_err(|_| CleanupInventoryError::Rejected("Revive successor Pod is invalid")),
    }
}

// formal: blocked — Read both exact cleanup PVC names and retain original native homes even after owner detachment. | Kube get_opt, metadata and BTreeSet | Check the original scope, captured home name and UID, native policy, and returned owner membership. | native_cleanup_inventory::cleanup_preserves_the_exact_retired_home
pub async fn prove_retirement_volumes_absent(
    volumes: &Api<PersistentVolumeClaim>,
    namespace: &str,
    member_name: &str,
    member_uid: &str,
    home: RetainedHome<'_>,
) -> Result<()> {
    let candidates = BTreeSet::from([home.name.to_owned(), format!("home-{member_name}")]);
    for name in candidates {
        let Some(volume) = volumes
            .get_opt(&name)
            .await
            .map_err(CleanupInventoryError::Provider)?
        else {
            continue;
        };
        if !cleanup_namespace_matches(volume.metadata.namespace.as_deref(), namespace) {
            return Err(CleanupInventoryError::Rejected(
                "retirement PVC is outside its namespace",
            ));
        }
        let owned = contains_original_pod_owner(
            owners(&volume).iter().map(|owner| owner.uid.as_str()),
            member_uid,
        );
        match cleanup_retirement_volume(
            volume.metadata.name.as_deref(),
            volume.metadata.uid.as_deref(),
            home.name,
            home.uid,
            home.native,
            owned,
        ) {
            RetirementVolume::Replaced => {
                return Err(CleanupInventoryError::Rejected(
                    "retirement home UID changed",
                ))
            }
            RetirementVolume::Present => {
                return Err(CleanupInventoryError::Unavailable(
                    "native retirement PVCs remain present",
                ))
            }
            RetirementVolume::Absent => {}
        }
    }
    Ok(())
}

// formal: blocked — Check the observed cleanup member identity and its one controlling Claim. | Kube metadata | Pass exact owner metadata to the checked owner rule and use the existing Runtime Wire DNS label check. | native_cleanup_inventory::cleanup_refuses_another_claim_owner
pub fn cleanup_member(
    namespace: &str,
    member: &DynamicObject,
    claim: &RetainedClaim<'_>,
) -> Result<()> {
    let owners = owners(member);
    let owner_ok = owners.first().is_some_and(|owner| {
        cleanup_owner_matches(
            &owner.api_version,
            crate::NATIVE_POOL_API_VERSION,
            &owner.kind,
            &owner.name,
            claim.name,
            &owner.uid,
            claim.uid,
            owner.controller,
        )
    });
    if !cleanup_member_identity(
        member.metadata.namespace.as_deref(),
        namespace,
        member.types.as_ref().map(|kind| kind.api_version.as_str()),
        member.types.as_ref().map(|kind| kind.kind.as_str()),
        member.metadata.uid.as_deref().is_some_and(dns_label),
        member.metadata.resource_version.as_deref(),
        dns_label(&member.name_any()),
        owners.len(),
        owner_ok,
    ) {
        return Err(CleanupInventoryError::Rejected(
            "native cleanup member has another owner",
        ));
    }
    Ok(())
}

pub enum CleanupMembersError<E> {
    Inventory(CleanupInventoryError),
    Volume(E),
}

// formal: blocked — Read the original cleanup-member candidates and validate their retained native homes before returning identities. | Kube get_opt and BTreeSet | Preserve candidate order, original member and volume UIDs, and existing native volume callback. | native_cleanup_inventory::cleanup_reads_exact_members_before_returning_them
pub async fn cleanup_members<E>(
    members: &Api<DynamicObject>,
    volumes: &Api<PersistentVolumeClaim>,
    namespace: &str,
    claim: RetainedClaim<'_>,
    validate_native_volume: impl Fn(
        &DynamicObject,
        &PersistentVolumeClaim,
        &str,
    ) -> std::result::Result<(), E>,
) -> std::result::Result<Vec<CleanupMember>, CleanupMembersError<E>> {
    let provider = |error| CleanupMembersError::Inventory(CleanupInventoryError::Provider(error));
    let candidates: BTreeSet<_> = std::iter::once(claim.name)
        .chain(claim.sandbox_name)
        .collect();
    let mut owned = Vec::new();
    for candidate in candidates {
        let Some(member) = members.get_opt(candidate).await.map_err(provider)? else {
            continue;
        };
        cleanup_member(namespace, &member, &claim).map_err(CleanupMembersError::Inventory)?;
        let name = member.name_any();
        let pvc_uid = if claim.native_home {
            let volume = volumes
                .get_opt(&format!("home-{name}"))
                .await
                .map_err(provider)?;
            if let Some(mut volume) = volume {
                let uid = volume.uid().ok_or(CleanupMembersError::Inventory(
                    CleanupInventoryError::Rejected("native cleanup PVC UID missing"),
                ))?;
                volume.metadata.deletion_timestamp = None;
                validate_native_volume(&member, &volume, &uid)
                    .map_err(CleanupMembersError::Volume)?;
                Some(uid)
            } else {
                None
            }
        } else {
            None
        };
        owned.push(CleanupMember {
            name,
            uid: member.uid().unwrap(),
            pvc_uid,
        });
    }
    Ok(owned)
}

// formal: blocked — Publish the complete Kubernetes snapshot only after a terminal checked page. | Kube LIST and Vec accumulation | Hold all objects locally while PageCursor checks every page against the observed version and continuation. | native_cleanup_inventory::cleanup_list_returns_only_a_qualified_snapshot
pub async fn complete<K>(api: &Api<K>) -> Result<Vec<K>>
where
    K: Clone + std::fmt::Debug + serde::de::DeserializeOwned + kube::Resource,
{
    let mut cursor = PageCursor::default();
    let mut objects = Vec::new();
    loop {
        let page = api
            .list(&cursor.params())
            .await
            .map_err(CleanupInventoryError::Provider)?;
        let complete = cursor.accept(&page).map_err(CleanupInventoryError::Page)?;
        objects.extend(page.items);
        if complete {
            if cursor.into_version().is_none() {
                return Err(CleanupInventoryError::Unavailable(
                    "native cleanup inventory has no version",
                ));
            }
            return Ok(objects);
        }
    }
}
