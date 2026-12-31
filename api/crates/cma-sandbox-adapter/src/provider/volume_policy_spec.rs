verus! {

pub open spec fn dns_label_byte(byte: u8) -> bool {
    (97 <= byte <= 122) || (48 <= byte <= 57) || byte == 45
}

pub open spec fn dns_endpoint(byte: u8) -> bool {
    (97 <= byte <= 122) || (48 <= byte <= 57) || (65 <= byte <= 90)
}

pub open spec fn provider_dns_label_rule(name: Seq<u8>, maximum: usize, valid: bool) -> bool {
    valid <==> (
        1 <= name.len() <= maximum
        && dns_endpoint(name[0]) && dns_endpoint(name[name.len() - 1])
        && (forall |i: int| 0 <= i < name.len() ==> dns_label_byte(#[trigger] name[i]))
    )
}

pub open spec fn provider_claim_rule(
    name: Seq<u8>, claim: Seq<u8>, implicit_create: bool, implicit_delete: bool,
    result: Result<(), ProviderClaimRefusal>,
) -> bool {
    let valid_names = provider_dns_label_rule(name, 63, true) && provider_dns_label_rule(claim, 253, true);
    &&& (result is Ok) <==> (valid_names && !implicit_create && !implicit_delete)
    &&& (result == Err(ProviderClaimRefusal::Name)) <==> !valid_names
    &&& (result == Err(ProviderClaimRefusal::Allocation)) <==> (valid_names && implicit_create)
    &&& (result == Err(ProviderClaimRefusal::Cleanup)) <==> (valid_names && !implicit_create && implicit_delete)
}

pub open spec fn volume_path_edge(path: Seq<u8>, end: int) -> bool {
    end == path.len() || path[end] == 47
}

pub open spec fn valid_volume_path_byte(path: Seq<u8>, start: int, i: int) -> bool {
    let byte = path[i];
    let segment_start = i == start || path[i - 1] == 47;
    let forbidden_segment = byte == 46 && segment_start && (
        volume_path_edge(path, i + 1)
        || (i + 1 < path.len() && path[i + 1] == 46 && volume_path_edge(path, i + 2))
    );
    &&& byte > 31 && byte != 127 && byte != 92
    &&& !(byte == 194 && i + 1 < path.len() && 128 <= path[i + 1] <= 159)
    &&& !(byte == 47 && (segment_start || i + 1 == path.len()))
    &&& !forbidden_segment
}

pub open spec fn provider_path_byte_rule(
    path: Seq<u8>, start: usize, index: usize, valid: bool,
) -> bool {
    valid <==> valid_volume_path_byte(path, start as int, index as int)
}

pub open spec fn provider_path_segments_valid(path: Seq<u8>, start: int) -> bool {
    start < path.len()
        && (forall |i: int| start <= i < path.len() ==> #[trigger] valid_volume_path_byte(path, start, i))
}

pub open spec fn provider_mount_path_rule(path: Seq<u8>, absolute: bool, valid: bool) -> bool {
    valid <==> (
        (absolute && path[0] == 47 && provider_path_segments_valid(path, 1))
        || (!absolute && provider_path_segments_valid(path, 0))
    )
}

pub open spec fn mount_at_or_below_rule(path: Seq<u8>, base: Seq<u8>, overlaps: bool) -> bool {
    let prefix = base.len() <= path.len()
        && (forall |i: int| 0 <= i < base.len() ==> #[trigger] path[i] == base[i]);
    overlaps <==> (prefix && (base.len() == path.len() || path[base.len() as int] == 47))
}

}
