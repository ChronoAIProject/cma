verus! {

pub open spec fn context_source_owned_view(observed: Option<ContextSourceOwner>) -> bool {
    match observed {
        None => true,
        Some(owner) => owner.source && owner.binding == Some(true),
    }
}

pub open spec fn context_source_owner_rule(observed: Option<ContextSourceOwner>, owned: bool) -> bool {
    owned <==> context_source_owned_view(observed)
}

pub open spec fn context_binding_owner_rule(root: bool, backend: Option<bool>,
    access: Option<ContextSourceOwner>, provider: Option<ContextSourceOwner>, owned: bool) -> bool {
    owned <==> root && backend == Some(true)
        && context_source_owned_view(access) && context_source_owned_view(provider)
}

pub open spec fn managed_status_ready_rule(identity: bool, filesystem: bool, credential: bool, restoring: bool, ready: bool) -> bool {
    ready <==> identity && filesystem && credential && !restoring
}

pub open spec fn managed_receipt_gate_rule(sequence: u64, matches: Option<bool>, exact: bool) -> bool {
    exact <==> sequence > 0 && matches == Some(true)
}

pub open spec fn managed_instruction_write_rule(path: bool, digest: Option<bool>, bytes: Option<bool>, exact: bool) -> bool {
    exact <==> path && digest == Some(true) && bytes == Some(true)
}

pub open spec fn guidance_bytes_allowed(bytes: Seq<u8>) -> bool {
    0 < bytes.len() <= 16 * 1024 && forall |i: int| 0 <= i < bytes.len() ==> bytes[i] != 0
}

pub open spec fn managed_guidance_bytes_rule(bytes: Seq<u8>, allowed: bool) -> bool {
    allowed <==> guidance_bytes_allowed(bytes)
}

pub open spec fn managed_guidance_history_rule(count: usize, rows: Seq<&[u8]>, allowed: bool) -> bool {
    allowed <==> rows.len() == count <= 8 && forall |i: int| 0 <= i < rows.len() ==> guidance_bytes_allowed(#[trigger] rows[i]@)
}

pub open spec fn managed_guidance_size_rule(guidance: usize, owner: usize, result: Option<usize>) -> bool {
    let total = guidance as int + owner as int + if owner == 0 { 0int } else { 2int };
    match result {
        Some(bytes) => total <= 32 * 1024 && bytes == total,
        None => total > 32 * 1024,
    }
}

}
