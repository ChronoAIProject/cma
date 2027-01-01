verus! {

pub open spec fn archive_directory_end_rule(errno: Option<i32>, complete: bool) -> bool {
    complete == (errno == Some(0))
}

pub open spec fn archive_directory_child_rule(name: Seq<u8>, child: bool) -> bool {
    child == (name != seq![b'.'] && name != seq![b'.', b'.'])
}

pub open spec fn archive_existing_path_rule(errno: Option<i32>, found: bool) -> bool {
    found == (errno == Some(ARCHIVE_EXISTS_ERRNO))
}

}
