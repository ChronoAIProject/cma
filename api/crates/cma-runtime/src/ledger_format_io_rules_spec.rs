verus! {

pub open spec fn format_file_metadata_rule(
    file: bool, links: u64, mode: u32, uid: u32, owner: u32, size: u64,
    refused: Option<MetadataHold>,
) -> bool {
    let single_link = links == 1;
    let private_mode = mode & 0o077 == 0;
    let same_owner = uid == owner;
    let size_fits = size <= 8192;
    &&& (refused == Some(MetadataHold::RegularFile) <==> !file)
    &&& (refused == Some(MetadataHold::SingleLink) <==> file && !single_link)
    &&& (refused == Some(MetadataHold::PrivateMode) <==> file && single_link && !private_mode)
    &&& (refused == Some(MetadataHold::EffectiveOwner) <==> file && single_link && private_mode && !same_owner)
    &&& (refused == Some(MetadataHold::Size) <==> file && single_link && private_mode && same_owner && !size_fits)
    &&& (refused.is_none() <==> file && single_link && private_mode && same_owner && size_fits)
}

pub open spec fn format_payload_size_rule(length: usize) -> bool {
    length < 8193
}

pub open spec fn writer_lock_size_rule(length: u64) -> bool {
    length == 0
}

pub open spec fn lock_operation_rule(create: bool, operation: (&str, bool)) -> bool {
    &&& operation.1 == create
    &&& (create ==> operation.0@ =~= "exclusive_lock"@)
    &&& (!create ==> operation.0@ =~= "lock_existing"@)
}


pub open spec fn format_read_probe_rule(limit: u64) -> bool {
    limit == 8193
}


pub open spec fn format_path_state_rule(
    observation: FormatPathObservation, state: FormatPathState,
) -> bool {
    &&& (state is Present <==> observation is Found)
    &&& (state is Absent <==> observation is NotFound)
    &&& (state is Hold <==> observation is Failed)
}

pub open spec fn format_ancestor_rule<Path>(
    directory: bool, path: Path, ancestor: Option<Path>,
) -> bool {
    &&& (ancestor.is_some() <==> directory)
    &&& (ancestor.is_some() ==> ancestor.unwrap() == path)
}

pub open spec fn format_directory_read_rule<Path>(
    present: bool, path: Path, read: FormatDirectoryRead<Path>,
) -> bool {
    &&& (read is Absent <==> !present)
    &&& (read is Inspect ==> read == FormatDirectoryRead::Inspect(path))
}

pub open spec fn format_creation_rule<Path>(
    present: bool, path: Path, step: FormatCreation<Path>,
) -> bool {
    &&& (step is Ascend <==> !present)
    &&& (step is Verify ==> step == FormatCreation::Verify(path))
}

}
