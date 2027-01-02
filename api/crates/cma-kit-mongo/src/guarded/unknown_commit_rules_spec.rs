verus! {
    pub open spec fn unknown_commit_read_rule<T, R>(
        commit_time: Option<T>,
        read: Option<Option<R>>,
        next: UnknownCommitRead<T, R>,
    ) -> bool {
        (next is ReadAt <==> commit_time.is_some() && read.is_none())
        && (next matches UnknownCommitRead::ReadAt(at) ==> commit_time == Some(at))
        && (next is Observed <==> commit_time.is_some() && read matches Some(Some(_)))
        && (next matches UnknownCommitRead::Observed(row) ==> read == Some(Some(row)))
        && (next is Unclear <==> commit_time.is_none() || read == Some(None))
    }
}
