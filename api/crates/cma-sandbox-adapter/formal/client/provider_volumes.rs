use cma_sandbox_adapter::provider_volume_policy::{
    mount_at_or_below, provider_claim, provider_dns_label, provider_mount_path, provider_path_byte,
    valid_volume_path_byte, ProviderClaimRefusal,
};
use cma_sandbox_adapter::provider_volumes::{
    provider_volume_refusal_detail, verify_provider_volumes, volume_problem, ProviderVolume, VolumeRefusal,
};
use vstd::prelude::*;
use vstd::utf8::encode_utf8;

verus! {

pub fn check_provider_volumes(volumes: &[ProviderVolume])
    requires
        volumes@.len() > 0,
        encode_utf8(volumes@[0].name@) =~= seq![b'h'],
        encode_utf8(volumes@[0].pvc.claim_name@) =~= seq![b'h'],
        volumes@[0].pvc.create_if_not_exists,
{
    assert(volume_problem(volumes@, 0) == Some(VolumeRefusal::Claim(ProviderClaimRefusal::Allocation)));
    let result = verify_provider_volumes(volumes);
    assert(result == Err(VolumeRefusal::Claim(ProviderClaimRefusal::Allocation))); // checks provider_volumes_rule with check_provider_volumes in provider_volumes::volume_admission_keeps_refusal_order_and_accepts_normalized_unicode
}

pub fn check_provider_dns_label() {
    let label: &[u8] = &[b'h'];
    assert(label@ =~= seq![b'h']);
    let good = provider_dns_label(label, 1);
    let too_long = provider_dns_label(label, 0);
    let hyphen: &[u8] = &[b'-'];
    assert(hyphen@ =~= seq![b'-']);
    let invalid = provider_dns_label(hyphen, 1);
    assert(good && !too_long && !invalid); // checks provider_dns_label_rule with check_provider_dns_label in provider_volumes::volume_admission_keeps_refusal_order_and_accepts_normalized_unicode
}

pub fn check_provider_claim() {
    let label: &[u8] = &[b'h'];
    assert(label@ =~= seq![b'h']);
    let both = provider_claim(label, label, true, true);
    let would_delete = provider_claim(label, label, false, true);
    let known = provider_claim(label, label, false, false);
    assert(both == Err(ProviderClaimRefusal::Allocation) && would_delete == Err(ProviderClaimRefusal::Cleanup) // checks provider_claim_rule with check_provider_claim in provider_volumes::volume_admission_keeps_refusal_order_and_accepts_normalized_unicode
        && known is Ok);
}

pub fn check_provider_path_byte() {
    let control_input: &[u8] = &[b'x', 0xc2, 0x9f];
    let letter_input: &[u8] = &[b'x', 0xc3, 0xa9];
    let slash_input: &[u8] = &[b'x', b'/', b'y'];
    let escaped_input: &[u8] = &[b'x', b'\\', b'y'];
    assert(control_input@ =~= seq![b'x', 0xc2u8, 0x9fu8]);
    assert(letter_input@ =~= seq![b'x', 0xc3u8, 0xa9u8]);
    assert(slash_input@ =~= seq![b'x', b'/', b'y']);
    assert(escaped_input@ =~= seq![b'x', b'\\', b'y']);
    let control = provider_path_byte(control_input, 0, 1);
    let letter = provider_path_byte(letter_input, 0, 1);
    let slash = provider_path_byte(slash_input, 0, 1);
    let escaped = provider_path_byte(escaped_input, 0, 1);
    assert(!control && letter && slash && !escaped); // checks provider_path_byte_rule with check_provider_path_byte in provider_volumes::volume_admission_refuses_implicit_allocation_escaping_and_overlapping_paths
}

pub fn check_provider_mount_path() {
    let mount: &[u8] = &[b'/', b'a'];
    assert(mount@ =~= seq![b'/', b'a']);
    assert forall |i: int| 1 <= i < mount@.len() implies
        #[trigger] valid_volume_path_byte(mount@, 1, i) by {
        assert(i == 1);
    }
    let absolute = provider_mount_path(mount, true);
    proof {
        show_rejected_mount_byte(mount@, 0);
    }
    let relative = provider_mount_path(mount, false);
    let root_path: &[u8] = &[b'/'];
    let parent_path: &[u8] = &[b'.', b'.', b'/', b'x'];
    assert(root_path@ =~= seq![b'/']);
    assert(parent_path@ =~= seq![b'.', b'.', b'/', b'x']);
    let root = provider_mount_path(root_path, true);
    proof {
        show_rejected_mount_byte(parent_path@, 0);
    }
    let parent = provider_mount_path(parent_path, false);
    assert(absolute && !relative && !root && !parent); // checks provider_mount_path_rule with check_provider_mount_path in provider_volumes::volume_admission_keeps_refusal_order_and_accepts_normalized_unicode
}

proof fn show_rejected_mount_byte(path: Seq<u8>, witness: int)
    requires 0 <= witness < path.len(), !valid_volume_path_byte(path, 0, witness),
    ensures !(forall |i: int| 0 <= i < path.len() ==> #[trigger] valid_volume_path_byte(path, 0, i)),
{
    if forall |i: int| 0 <= i < path.len() ==> #[trigger] valid_volume_path_byte(path, 0, i) {
        assert(valid_volume_path_byte(path, 0, witness));
    }
}

pub fn check_mount_at_or_below() {
    let parent: &[u8] = &[b'/', b'a'];
    let child: &[u8] = &[b'/', b'a', b'/', b'b'];
    let sibling: &[u8] = &[b'/', b'a', b'b'];
    assert(parent@ =~= seq![b'/', b'a']);
    assert(child@ =~= seq![b'/', b'a', b'/', b'b']);
    assert(sibling@ =~= seq![b'/', b'a', b'b']);
    let matched = mount_at_or_below(child, parent);
    let same = mount_at_or_below(parent, parent);
    let different = mount_at_or_below(sibling, parent);
    assert(matched && same && !different); // checks mount_at_or_below_rule with check_mount_at_or_below in provider_volumes::one_claim_can_supply_separate_home_and_runtime_state_mounts
}

pub fn check_provider_volume_refusal_detail() {
    let names = provider_volume_refusal_detail(VolumeRefusal::Claim(ProviderClaimRefusal::Name));
    let allocate = provider_volume_refusal_detail(VolumeRefusal::Claim(ProviderClaimRefusal::Allocation));
    let cleanup = provider_volume_refusal_detail(VolumeRefusal::Claim(ProviderClaimRefusal::Cleanup));
    let paths = provider_volume_refusal_detail(VolumeRefusal::Paths);
    let overlap = provider_volume_refusal_detail(VolumeRefusal::Overlap);
    assert(names@ == "volume and claim names must be provider DNS labels"@ && allocate@ == "volume claims must be allocated before runtime creation"@ && cleanup@ == "volume cleanup must remain under durable CMA authority"@ && paths@ == "volume paths must be normalized and cannot replace root"@ && overlap@ == "volume names and mount paths must not overlap"@); // checks provider_volume_refusal_detail_rule with check_provider_volume_refusal_detail in provider_volumes::volume_admission_keeps_refusal_order_and_accepts_normalized_unicode
}

}
