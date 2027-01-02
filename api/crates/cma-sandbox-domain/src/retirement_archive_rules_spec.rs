verus! {

pub open spec fn retirement_archive_pending_result<T>(archive: Option<Option<T>>, pending: bool) -> bool {
    pending <==> (archive matches Some(verification) && verification is None)
}

}
