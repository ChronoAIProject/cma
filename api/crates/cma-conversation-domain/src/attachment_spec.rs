verus! {

pub open spec fn selected_revision(share_id: &str, revision: u64, selected: Seq<(&str, u64)>) -> bool {
    exists |i: int| 0 <= i < selected.len()
        && (#[trigger] selected[i]).0@ == share_id@ && selected[i].1 == revision
}

pub open spec fn qualifying_link(share: (bool, &str, u64, bool), selected: Seq<(&str, u64)>) -> bool {
    &&& share.0 && share.3
    &&& selected_revision(share.1, share.2, selected)
}

pub open spec fn attachment_write_link(
    view_write: bool,
    share_id: &str,
    revision: u64,
    accepted_link: bool,
    selected: Seq<(&str, u64)>,
    result: bool,
) -> bool {
    result == qualifying_link((view_write, share_id, revision, accepted_link), selected)
}

pub open spec fn attachment_upload(
    owns_home: bool,
    shares: Seq<(bool, &str, u64, bool)>,
    selected: Seq<(&str, u64)>,
    result: bool,
) -> bool {
    result == (owns_home || exists |i: int| 0 <= i < shares.len()
        && qualifying_link(#[trigger] shares[i], selected))
}

}
