use serde::{Deserialize, Serialize};

use super::volume_policy::{
    mount_at_or_below, provider_claim, provider_mount_path, ProviderClaimRefusal,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("volumes_spec.rs");

/// Mount a previously provisioned, namespaced volume through the sandbox provider.
/// Allocation, ownership and release remain the caller's durable responsibility.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(
    not(verus_keep_ghost),
    serde(rename_all = "camelCase", deny_unknown_fields)
)]
pub struct ProviderVolume {
    pub name: String,
    pub pvc: ProviderPersistentVolumeClaim,
    pub mount_path: String,
    pub read_only: bool,
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub sub_path: Option<String>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(
    not(verus_keep_ghost),
    serde(rename_all = "camelCase", deny_unknown_fields)
)]
pub struct ProviderPersistentVolumeClaim {
    pub claim_name: String,
    /// Always false: provider-side implicit allocation has no CMA ownership fence.
    pub create_if_not_exists: bool,
    /// Always false: only recorded CMA cleanup may release a durable home.
    pub delete_on_sandbox_termination: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum VolumeRefusal {
    Claim(ProviderClaimRefusal),
    Paths,
    Overlap,
}

// formal: core — Map the first checked mount refusal to its original diagnostic. | provider::volumes::verify_provider_volumes
pub fn validate(volumes: &[ProviderVolume]) -> Result<(), &'static str> {
    verify_provider_volumes(volumes).map_err(provider_volume_refusal_detail)
}

#[cfg_attr(verus_keep_ghost, verus_spec(detail => ensures
    provider_volume_refusal_detail_rule(refusal, detail)
))]
pub fn provider_volume_refusal_detail(refusal: VolumeRefusal) -> &'static str {
    match refusal {
        VolumeRefusal::Claim(ProviderClaimRefusal::Name) => {
            "volume and claim names must be provider DNS labels"
        }
        VolumeRefusal::Claim(ProviderClaimRefusal::Allocation) => {
            "volume claims must be allocated before runtime creation"
        }
        VolumeRefusal::Claim(ProviderClaimRefusal::Cleanup) => {
            "volume cleanup must remain under durable CMA authority"
        }
        VolumeRefusal::Paths => "volume paths must be normalized and cannot replace root",
        VolumeRefusal::Overlap => "volume names and mount paths must not overlap",
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provider_volumes_rule(volumes@, result)))]
pub fn verify_provider_volumes(volumes: &[ProviderVolume]) -> Result<(), VolumeRefusal> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= volumes@.len(),
            forall |i: int| 0 <= i < index ==> #[trigger] volume_problem(volumes@, i) is None,
        decreases volumes@.len() - index,
    ))]
    while index < volumes.len() {
        let volume = &volumes[index];
        let claim = provider_claim(
            volume.name.as_str().as_bytes(),
            volume.pvc.claim_name.as_str().as_bytes(),
            volume.pvc.create_if_not_exists,
            volume.pvc.delete_on_sandbox_termination,
        );
        if let Err(refusal) = claim {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(volume_problem(volumes@, index as int) == Some(VolumeRefusal::Claim(refusal)));
            }
            return Err(VolumeRefusal::Claim(refusal));
        }
        let mount = volume.mount_path.as_str().as_bytes();
        let mount_matches = provider_mount_path(mount, true);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(mount@ =~= encode_utf8(volume.mount_path@));
            assert(provider_mount_path_rule(mount@, true, mount_matches));
            assert(mount_matches == provider_mount_path_rule(mount@, true, true));
        }
        let paths_match = if mount_matches {
            match &volume.sub_path {
                Some(path) => {
                    let bytes = path.as_str().as_bytes();
                    let admitted = provider_mount_path(bytes, false);
                    #[cfg(verus_keep_ghost)]
                    ::vstd::prelude::proof! {
                        assert(volume.sub_path is Some);
                        assert(path@ =~= volume.sub_path->Some_0@);
                        assert(bytes@ =~= encode_utf8(path@));
                        assert(provider_mount_path_rule(bytes@, false, admitted));
                        assert(admitted == provider_mount_path_rule(bytes@, false, true));
                        assert(admitted == volume_subpath_admitted(volume.sub_path));
                    }
                    admitted
                }
                None => {
                    #[cfg(verus_keep_ghost)]
                    ::vstd::prelude::proof! {
                        assert(volume_subpath_admitted(volume.sub_path));
                    }
                    true
                }
            }
        } else {
            false
        };
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(paths_match == volume_paths_admitted(*volume));
        }
        if !paths_match {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(volume_problem(volumes@, index as int) == Some(VolumeRefusal::Paths));
            }
            return Err(VolumeRefusal::Paths);
        }

        let mut previous_index = 0;
        #[cfg_attr(verus_keep_ghost, verus_spec(
            invariant previous_index <= index < volumes@.len(),
                *volume == volumes@[index as int],
                mount@ == encode_utf8(volume.mount_path@),
                forall |i: int| 0 <= i < index ==> #[trigger] volume_problem(volumes@, i) is None,
                volume_problem(volumes@, index as int) is None
                    || volume_problem(volumes@, index as int) == Some(VolumeRefusal::Overlap),
                forall |i: int| 0 <= i < previous_index ==>
                    !(#[trigger] volume_mount_conflict(volumes@[i], volumes@[index as int])),
            decreases index - previous_index,
        ))]
        while previous_index < index {
            let previous = &volumes[previous_index];
            let previous_mount = previous.mount_path.as_str().as_bytes();
            let overlap = previous.name.as_str() == volume.name.as_str()
                || mount_at_or_below(previous_mount, mount)
                || mount_at_or_below(mount, previous_mount);
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(overlap == volume_mount_conflict(*previous, *volume));
            }
            if overlap {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    assert(volume_mount_conflict(volumes@[previous_index as int], volumes@[index as int]));
                    assert(volume_problem(volumes@, index as int) == Some(VolumeRefusal::Overlap));
                }
                return Err(VolumeRefusal::Overlap);
            }
            previous_index += 1;
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(volume_problem(volumes@, index as int) is None);
        }
        index += 1;
    }
    Ok(())
}
