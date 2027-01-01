verus! {

pub open spec fn archive_path_anchor_rule(target: &str, anchor: ArchivePathAnchor) -> bool {
    match anchor {
        ArchivePathAnchor::DescriptorLink => target@ == "linux"@,
        ArchivePathAnchor::NativePath => target@ == "macos"@,
        ArchivePathAnchor::Unsupported => target@ != "linux"@ && target@ != "macos"@,
    }
}

pub open spec fn archive_native_path_end_rule(path: Seq<u8>, end: Option<usize>) -> bool {
    match end {
        Some(offset) => offset < path.len() && path[offset as int] == 0
            && (forall |i: int| 0 <= i < offset ==> #[trigger] path[i] != 0),
        None => forall |i: int| 0 <= i < path.len() ==> #[trigger] path[i] != 0,
    }
}

pub open spec fn archive_xattr_query_rule(capacity: usize, query: bool) -> bool {
    !query <==> capacity > 0
}

pub open spec fn archive_walk_part_rule<'a>(part: ArchiveDirectoryPart<'a>, result: Result<Option<&'a [u8]>, ()>) -> bool {
    match part {
        ArchiveDirectoryPart::Root => result == Ok(None),
        ArchiveDirectoryPart::Name(name) => result == Ok(Some(name)),
        ArchiveDirectoryPart::Unsupported => result == Err(()),
    }
}

pub open spec fn archive_root_part_rule(part: Option<ArchiveDirectoryPart<'_>>, result: bool) -> bool {
    result <==> part is Some && part->Some_0 is Root
}

}
