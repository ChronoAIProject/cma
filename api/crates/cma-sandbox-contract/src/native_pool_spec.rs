use cma_runtime_wire::agent_sandbox::model::dns_label_rule;

verus! {

pub open spec fn cleanup_member_identity(
    name: String,
    identity: String,
    storage_identity: Option<String>,
    member: NativePoolMember,
) -> bool {
    &&& member.name@ == name@
    &&& member.uid@ == identity@
    &&& member.pvc_uid == storage_identity
}


pub open spec fn cleanup_member_labels(member: &NativePoolMember) -> bool {
    &&& dns_label_rule(vstd::utf8::encode_utf8(member.name@))
    &&& dns_label_rule(vstd::utf8::encode_utf8(member.uid@))
    &&& match member.pvc_uid {
        Some(uid) => dns_label_rule(vstd::utf8::encode_utf8(uid@)),
        None => true,
    }
}

pub open spec fn cleanup_labels_prefix(members: Seq<NativePoolMember>, stop: int) -> bool {
    forall |i: int| 0 <= i < stop ==> cleanup_member_labels(&#[trigger] members[i])
}

pub open spec fn cleanup_members<Request>(claim: Option<&Request>, members: Seq<NativePoolMember>) -> bool {
    &&& (claim is Some || members.len() == 0)
    &&& members.len() <= 16
    &&& cleanup_labels_prefix(members, members.len() as int)
}

pub open spec fn cleanup_name_matches(members: Seq<NativePoolMember>, i: int, j: int) -> bool {
    members[i].name@ == members[j].name@
}

pub open spec fn cleanup_name_new(members: Seq<NativePoolMember>, index: int, stop: int) -> bool {
    forall |previous: int| 0 <= previous < stop ==>
        !(#[trigger] cleanup_name_matches(members, index, previous))
}

pub open spec fn cleanup_distinct_prefix(members: Seq<NativePoolMember>, stop: int) -> bool {
    forall |i: int| 0 <= i < stop ==> #[trigger] cleanup_name_new(members, i, i)
}

pub open spec fn cleanup_names_distinct(members: Seq<NativePoolMember>) -> bool {
    cleanup_distinct_prefix(members, members.len() as int)
}


pub open spec fn native_claim_authority_result(authority: NativeClaimAuthority<'_>, valid: bool) -> bool {
    valid <==> {
        &&& authority.generation > 0
        &&& (authority.home.mode as u8, authority.home.capacity_gib, authority.home.storage_class@,
            authority.home.template_name@, authority.home.template_generation@)
            == (authority.template_home.mode as u8, authority.template_home.capacity_gib,
                authority.template_home.storage_class@, authority.template_home.template_name@,
                authority.template_home.template_generation@)
        &&& cma_runtime_wire::provider_finality::provider_finality_digest_rule(vstd::utf8::encode_utf8(authority.digest@))
        &&& dns_label_rule(vstd::utf8::encode_utf8(authority.service_account@))
        &&& match authority.runtime_class {
            Some(class) => dns_label_rule(vstd::utf8::encode_utf8(class@)),
            None => authority.runtime_class is None,
        }
        &&& forall |i: int| 0 <= i < authority.pull_secrets@.len() ==> dns_label_rule(vstd::utf8::encode_utf8((#[trigger] authority.pull_secrets@[i])@))
        &&& forall |i: int| 0 <= i < authority.provider_names@.len() ==> dns_label_rule(vstd::utf8::encode_utf8((#[trigger] authority.provider_names@[i])@))
    }
}


pub open spec fn native_pool_shape_result(
    shape: NativePoolShape<'_>, encoded: Option<Result<usize, ()>>, pin: Option<Option<(&str, &str)>>,
    result: NativePoolShapeStep,
) -> bool {
    let full = shape.home.mode is NativeVctFullHomeV2;
    let layout_exact = shape.layout matches Some(layout) && layout@ == shape.required_layout@;
    if shape.cold_canary && !full {
        result matches NativePoolShapeStep::Refused(detail) && detail@ == "runtime canary pools require native full-home allocation"@
    } else if full && !layout_exact {
        result matches NativePoolShapeStep::Refused(detail) && detail@ == "image does not support full /home initialization"@
    } else {
        match encoded {
            None => result is ReadEncoding,
            Some(Err(())) => result matches NativePoolShapeStep::Refused(detail) && detail@ == "invalid native pool configuration"@,
            Some(Ok(length)) if length > 65_536 => result matches NativePoolShapeStep::Refused(detail) && detail@ == "native pool configuration exceeds its bound"@,
            Some(Ok(_)) => match pin {
                None => result is ReadImagePin,
                Some(None) => result matches NativePoolShapeStep::Refused(detail) && detail@ == "pool image must be pinned by digest"@,
                Some(Some((name, digest))) => {
                    let image = shape.image@;
                    let qualified = name@.len() > 0
                        && cma_runtime_wire::provider_finality::provider_finality_digest_rule(vstd::utf8::encode_utf8(digest@))
                        && vstd::utf8::encode_utf8(image).len() <= 2048
                        && (forall |i: int| 0 <= i < image.len() ==> !(#[trigger] image[i]).is_whitespace())
                        && 1 <= shape.cpu_millis <= 1_048_576 && 1 <= shape.memory_mib <= 1_048_576
                        && dns_label_rule(vstd::utf8::encode_utf8(shape.home.storage_class@))
                        && (shape.home.mode is LegacySnapshot ==> dns_label_rule(vstd::utf8::encode_utf8(shape.home.template_name@)));
                    if qualified { result is Accepted } else {
                        result matches NativePoolShapeStep::Refused(detail) && detail@ == "invalid native warm pool configuration"@
                    }
                },
            },
        }
    }
}


pub open spec fn native_pool_image_result(
    recorded: bool, contract: Option<&str>, bootstrap: Option<&str>, current_contract: &str,
    current_bootstrap: &str, result: NativePoolImage,
) -> bool {
    let legacy = recorded && (contract matches Some(label) && label@ == "3"@);
    if legacy {
        if bootstrap matches Some(label) && label@ == "1"@ {
            result is Accepted
        } else {
            result matches NativePoolImage::BootstrapMismatch(detail) && detail@ == "recorded image does not support runtime pool assignment"@
        }
    } else if !(contract matches Some(label) && label@ == current_contract@) {
        result is ContractMismatch
    } else if !(bootstrap matches Some(label) && label@ == current_bootstrap@) {
        result matches NativePoolImage::BootstrapMismatch(detail) && detail@ == "image does not support runtime pool assignment"@
    } else {
        result is Accepted
    }
}

}
