use crate::enforcement::same_bytes;

verus! {

pub open spec fn import_dot_name(name: Seq<u8>) -> bool {
    same_bytes(name, b"."@) || same_bytes(name, b".."@)
}

pub open spec fn import_component_rule(name: Seq<u8>, result: ImportComponent) -> bool {
    let single = name.len() > 0 && !import_dot_name(name)
        && (forall|i: int| 0 <= i < name.len() ==> #[trigger] name[i] != b'/');
    let contains_nul = exists|i: int| 0 <= i < name.len() && #[trigger] name[i] == 0;
    &&& (result is SingleNameRequired <==> !single)
    &&& (result is NullByte <==> single && contains_nul)
    &&& (result is Accepted <==> single && !contains_nul)
}

pub open spec fn import_directory_skip_rule(name: Seq<u8>, skip: bool) -> bool {
    skip <==> import_dot_name(name)
}

pub open spec fn import_owned_file_rule(
    regular: bool, size: u64, limit: u64, uid: u32, owner: u32, allowed: bool,
) -> bool {
    allowed <==> regular && uid == owner && !(limit < size)
}

pub open spec fn import_private_mode_rule(links: u64, mode: u32, allowed: bool) -> bool {
    allowed <==> links == 1 && mode & 63u32 == 0
}

pub open spec fn import_sealed_mode_rule(links: u64, mode: u32, allowed: bool) -> bool {
    allowed <==> links == 1 && mode & 511u32 == 256
}

pub open spec fn import_read_size_rule(read: u64, expected: u64, complete: bool) -> bool {
    complete <==> read as int - expected as int == 0
}

pub open spec fn import_hash_chunk_rule(remaining: u64, buffer: u64, chunk: u64) -> bool {
    &&& chunk <= remaining
    &&& chunk <= buffer
    &&& (chunk == remaining || chunk == buffer)
}


pub open spec fn import_private_file_rule(
    regular: bool, links: u64, mode: u32, uid: u32, owner: u32, allowed: bool,
) -> bool {
    allowed <==> regular && links == 1 && mode & 63u32 == 0 && uid == owner
}

pub open spec fn import_bounded_private_file_rule(
    regular: bool, size: u64, limit: u64, links: u64, mode: u32, uid: u32, owner: u32,
    allowed: bool,
) -> bool {
    allowed <==> regular && links == 1 && mode & 63u32 == 0 && uid == owner && size <= limit
}


pub open spec fn import_file_identity_rule(
    retained: Identity, observed: Identity, result: bool,
) -> bool {
    result <==> retained == observed
}

}
