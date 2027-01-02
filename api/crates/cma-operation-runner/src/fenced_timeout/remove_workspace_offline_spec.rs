verus! {

pub open spec fn removal_segment_character(scalar: char) -> bool {
    scalar != '/' && 31 < scalar as int && !(127 <= scalar as int <= 159)
}

pub open spec fn removal_segment_prefix(value: Seq<char>, rest: Seq<char>) -> bool {
    let read = value.len() - rest.len();
    &&& 0 <= read <= value.len()
    &&& rest =~= value.skip(read)
    &&& forall |i: int| 0 <= i < read ==> removal_segment_character(#[trigger] value[i])
}

pub open spec fn removal_directory_segment_result(value: &str, result: bool) -> bool {
    result <==> value@.len() != 0 && value@ != "."@ && value@ != ".."@
        && forall |i: int| 0 <= i < value@.len() ==> removal_segment_character(#[trigger] value@[i])
}

pub open spec fn removal_directory_root_result(home: &str, name: &str, name_valid: bool, observed: &str, result: bool) -> bool {
    result <==> name_valid && observed@ == home@ + name@
}

pub open spec fn removal_directory_worktree_result(root: &str, name: &str, ordinal: Option<u64>, observed: &str, result: bool) -> bool {
    result <==> (ordinal matches Some(number) && number > 0)
        && observed@ == root@ + "/.worktrees/"@ + name@
}

pub open spec fn removal_home_identity_result<I,E>(observed: Option<Result<I,E>>, result: Result<I,RemovalHomeError<E>>) -> bool {
    match result {
        Ok(identity) => observed == Some(Ok(identity)),
        Err(RemovalHomeError::NotReady) => observed is None,
        Err(RemovalHomeError::Corrupt(error)) => observed == Some(Err(error)),
    }
}

}
