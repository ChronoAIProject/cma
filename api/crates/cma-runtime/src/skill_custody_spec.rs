use vstd::string::StringSliceAdditionalSpecFns;
verus! {

pub open spec fn same_device_rule(source: u64, destination: u64, result: bool) -> bool {
    result <==> source == destination
}

pub open spec fn volume_directory_rule(root_dir: bool, entry_dir: bool, root_dev: u64, entry_dev: u64, result: bool) -> bool {
    result <==> (root_dev == entry_dev && root_dir && entry_dir)
}

pub open spec fn recorded_inode_rule(saved: u64, current: u64, result: bool) -> bool {
    result <==> current == saved
}

pub open spec fn held_directory_rule(current: (u64,u64), held: (u64,u64), result: bool) -> bool {
    result <==> current == held
}

pub open spec fn isolation_intact_rule(observed: Option<(u64,u64)>, original: (u64,u64), result: bool) -> bool {
    result <==> observed == Some(original)
}

pub open spec fn pending_displacement_rule(record: Option<(bool,Option<(u64,u64)>)>, result: (bool, Option<(u64,u64)>)) -> bool {
    &&& result.0 == record.is_some()
    &&& result.1 == if record is Some && !record->Some_0.0 { record->Some_0.1 } else { None }
}

pub open spec fn exchange_owned_rule(observation: Option<(u64, u64)>, result: bool) -> bool {
    result <==> observation is Some && observation->Some_0.0 == observation->Some_0.1
}

pub open spec fn state_volume_rule(entry: &str, result: bool) -> bool {
    result <==> entry@ == "extract"@
}

pub open spec fn allocation_name_rule(saved: &str, requested: &str, result: bool) -> bool {
    result <==> saved@ == requested@
}

pub open spec fn vacant_directory_rule(entries: usize, result: bool) -> bool {
    result <==> entries < 1
}

pub open spec fn stage_record_rule(regular: bool, links: u64, length: u64, result: bool) -> bool {
    result <==> (length < 1025 && links == 1 && regular)
}

pub open spec fn receipt_file_rule(regular: bool, links: u64, length: u64, result: bool) -> bool {
    result <==> (length < 4097 && links == 1 && regular)
}

pub open spec fn receipt_read_rule(length: usize, result: bool) -> bool {
    result <==> length < 4097
}

pub open spec fn missing_entry_rule(code: &str, result: bool) -> bool {
    result <==> code@ == "file_not_found"@
}

}
