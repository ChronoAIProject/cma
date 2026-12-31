use super::volume_policy::{mount_at_or_below_rule, provider_dns_label_rule, provider_mount_path_rule};
use vstd::utf8::encode_utf8;

verus! {

pub open spec fn volume_mount_conflict(earlier: ProviderVolume, current: ProviderVolume) -> bool {
    let first = encode_utf8(earlier.mount_path@);
    let second = encode_utf8(current.mount_path@);
    earlier.name@ == current.name@
        || mount_at_or_below_rule(first, second, true)
        || mount_at_or_below_rule(second, first, true)
}

pub open spec fn volume_paths_admitted(volume: ProviderVolume) -> bool {
    provider_mount_path_rule(encode_utf8(volume.mount_path@), true, true)
        && volume_subpath_admitted(volume.sub_path)
}

pub open spec fn volume_subpath_admitted(sub_path: Option<String>) -> bool {
    match sub_path {
        None => true,
        Some(path) => provider_mount_path_rule(encode_utf8(path@), false, true),
    }
}

pub open spec fn volume_problem(volumes: Seq<ProviderVolume>, index: int) -> Option<VolumeRefusal> {
    let volume = volumes[index];
    let names = provider_dns_label_rule(encode_utf8(volume.name@), 63, true)
        && provider_dns_label_rule(encode_utf8(volume.pvc.claim_name@), 253, true);
    if !names {
        Some(VolumeRefusal::Claim(ProviderClaimRefusal::Name))
    } else if volume.pvc.create_if_not_exists {
        Some(VolumeRefusal::Claim(ProviderClaimRefusal::Allocation))
    } else if volume.pvc.delete_on_sandbox_termination {
        Some(VolumeRefusal::Claim(ProviderClaimRefusal::Cleanup))
    } else if !volume_paths_admitted(volume) {
        Some(VolumeRefusal::Paths)
    } else if exists |earlier: int| 0 <= earlier < index
        && #[trigger] volume_mount_conflict(volumes[earlier], volume)
    {
        Some(VolumeRefusal::Overlap)
    } else {
        None
    }
}

pub open spec fn provider_volumes_rule(volumes: Seq<ProviderVolume>, result: Result<(), VolumeRefusal>) -> bool {
    &&& (result is Ok) <==> (forall |index: int| 0 <= index < volumes.len()
        ==> #[trigger] volume_problem(volumes, index) is None)
    &&& result is Err ==> exists |first: int| 0 <= first < volumes.len()
        && #[trigger] volume_problem(volumes, first) == Some(result->Err_0)
        && (forall |earlier: int| 0 <= earlier < first ==> #[trigger] volume_problem(volumes, earlier) is None)
}

}

verus! {

pub open spec fn provider_volume_refusal_detail_rule(refusal: VolumeRefusal, detail: &str) -> bool {
    detail@ == match refusal {
        VolumeRefusal::Claim(ProviderClaimRefusal::Name) => "volume and claim names must be provider DNS labels"@,
        VolumeRefusal::Claim(ProviderClaimRefusal::Allocation) => "volume claims must be allocated before runtime creation"@,
        VolumeRefusal::Claim(ProviderClaimRefusal::Cleanup) => "volume cleanup must remain under durable CMA authority"@,
        VolumeRefusal::Paths => "volume paths must be normalized and cannot replace root"@,
        VolumeRefusal::Overlap => "volume names and mount paths must not overlap"@,
    }
}

}
