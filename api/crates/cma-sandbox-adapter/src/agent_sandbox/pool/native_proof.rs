//! Re-observe the exact durable home authority owned by a native Claim.

use k8s_openapi::{api::core::v1::PersistentVolumeClaim, apimachinery::pkg::apis::meta::v1::Time};
use kube::{api::DynamicObject, Api, Resource, ResourceExt};
use serde::de::DeserializeOwned;

use super::{
    native_proof_policy::{
        native_home_claim_matches, native_home_resource_revision, native_home_revision_reusable,
        NativeRevisionView,
    },
    native_vct_recovery_policy::{
        native_recovery_attachment, native_recovery_live, native_recovery_spec,
        native_recovery_uid, MemberSpecError,
    },
    NATIVE_HOME_ANNOTATION,
};

/// The UID and resourceVersion of each object in a previously validated home.
#[derive(Clone, PartialEq, Eq)]
pub struct NativeHomeRevision([(String, String); 3]);

pub enum NativeHomeProofError<E> {
    Provider(kube::Error),
    Unavailable(&'static str),
    Rejected(&'static str),
    Authority(E),
    Drifted,
}

type Result<T, E> = std::result::Result<T, NativeHomeProofError<E>>;

pub struct NativeHomeRead<'a, O, H> {
    pub claims: &'a Api<DynamicObject>,
    pub claim_name: &'a str,
    pub claim_uid: &'a str,
    pub member_name: &'a str,
    pub members: &'a Api<DynamicObject>,
    pub volume_name: &'a str,
    pub volumes: &'a Api<PersistentVolumeClaim>,
    pub origin: &'a O,
    pub home: &'a H,
}

// formal: core — Qualify the actual metadata and retain its original UID and resourceVersion. | agent_sandbox::pool::native_proof_policy::native_home_resource_revision
fn revision(object: &impl Resource) -> Option<(String, String)> {
    let metadata = object.meta();
    let (uid, version) = native_home_resource_revision(
        metadata.deletion_timestamp.is_some(),
        metadata.uid.as_deref(),
        metadata.resource_version.as_deref(),
    )?;
    Some((uid.to_owned(), version.to_owned()))
}

// formal: no decision — Borrow the three original observations in Claim, member and volume order.
fn revision_view(revision: &NativeHomeRevision) -> NativeRevisionView<'_> {
    let [claim, member, volume] = &revision.0;
    NativeRevisionView {
        claim: (&claim.0, &claim.1),
        member: (&member.0, &member.1),
        volume: (&volume.0, &volume.1),
    }
}

// formal: core — Use the actual successful Claim and suppress a creation timestamp for a terminating object. | agent_sandbox::pool::native_vct_recovery_policy::native_recovery_live
pub fn claim_creation_timestamp(claim: DynamicObject) -> Option<Time> {
    native_recovery_live(
        claim
            .metadata
            .creation_timestamp
            .map(|time| (time, claim.metadata.deletion_timestamp.is_some())),
    )
}

// formal: blocked — Observe and qualify the three exact home resources. | Kubernetes GET, original retained home and attachment validators | Consume Claim first. Reuse only after the actual three live revisions match the prior witness. Otherwise validate Claim, member and volume in order, then report retained spec drift. | native_home_proof::only_the_exact_three_live_revisions_can_reuse_home_authority
pub async fn prove_native_home_version<O, H, E>(
    read: NativeHomeRead<'_, O, H>,
    prior: Option<&NativeHomeRevision>,
    desired_claim: impl FnOnce() -> std::result::Result<DynamicObject, E>,
    verify_claim: impl FnOnce(&DynamicObject, &DynamicObject) -> std::result::Result<(), E>,
    assigned_member: impl FnOnce(&DynamicObject) -> std::result::Result<Option<String>, E>,
    member_spec: impl FnOnce(
        &DynamicObject,
    )
        -> std::result::Result<std::result::Result<bool, MemberSpecError<E>>, E>,
    attachment: impl FnOnce(&PersistentVolumeClaim) -> std::result::Result<H, E>,
) -> Result<(DynamicObject, Option<NativeHomeRevision>, bool), E>
where
    O: DeserializeOwned + PartialEq,
    H: PartialEq,
{
    let (claim, member, volume) = tokio::join!(
        read.claims.get_opt(read.claim_name),
        read.members.get_opt(read.member_name),
        read.volumes.get_opt(read.volume_name),
    );
    let claim =
        claim
            .map_err(NativeHomeProofError::Provider)?
            .ok_or(NativeHomeProofError::Unavailable(
                "native claim no longer exists",
            ))?;
    let current_revision = revision(&claim).and_then(|claim| {
        let member = revision(member.as_ref().ok()?.as_ref()?)?;
        let volume = revision(volume.as_ref().ok()?.as_ref()?)?;
        Some(NativeHomeRevision([claim, member, volume]))
    });
    if native_home_revision_reusable(
        current_revision.as_ref().map(revision_view),
        prior.map(revision_view),
    ) {
        let member = member.map_err(NativeHomeProofError::Provider)?.ok_or(
            NativeHomeProofError::Unavailable("native Sandbox no longer exists"),
        )?;
        return Ok((member, current_revision, true));
    }
    let desired = desired_claim().map_err(NativeHomeProofError::Authority)?;
    verify_claim(&claim, &desired).map_err(NativeHomeProofError::Authority)?;
    if !native_home_claim_matches(
        read.claim_name,
        &desired.name_any(),
        claim.metadata.uid.as_deref(),
        read.claim_uid,
    ) {
        return Err(NativeHomeProofError::Rejected("native claim UID changed"));
    }
    let current_member = assigned_member(&claim).map_err(NativeHomeProofError::Authority)?;
    if !native_recovery_uid(current_member.as_deref(), read.member_name) {
        return Err(NativeHomeProofError::Rejected(
            "native claim changed its assigned Sandbox",
        ));
    }
    let encoded =
        claim
            .annotations()
            .get(NATIVE_HOME_ANNOTATION)
            .ok_or(NativeHomeProofError::Rejected(
                "native claim home authority missing",
            ))?;
    let recorded: O = serde_json::from_str(encoded)
        .map_err(|_| NativeHomeProofError::Rejected("invalid native home authority"))?;
    if &recorded != read.origin {
        return Err(NativeHomeProofError::Rejected(
            "native claim home authority changed",
        ));
    }
    let member = member.map_err(NativeHomeProofError::Provider)?.ok_or(
        NativeHomeProofError::Unavailable("native Sandbox no longer exists"),
    )?;
    let evidence = member_spec(&member).map_err(NativeHomeProofError::Authority)?;
    let drifted = native_recovery_spec(evidence)
        .map_err(NativeHomeProofError::Authority)?
        .ok_or(NativeHomeProofError::Rejected(
            "native Sandbox home authority changed",
        ))?;
    let volume = volume.map_err(NativeHomeProofError::Provider)?.ok_or(
        NativeHomeProofError::Unavailable("native PVC no longer exists"),
    )?;
    if &attachment(&volume).map_err(NativeHomeProofError::Authority)? != read.home {
        return Err(NativeHomeProofError::Rejected(
            "native home identity changed",
        ));
    }
    native_recovery_attachment(
        drifted,
        Ok((member, current_revision, false)),
        NativeHomeProofError::Drifted,
    )
}
