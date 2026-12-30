verus! {
    pub open spec fn writer_batch_stamp_rule(
        head: PublicationBinding<'_>,
        rows: usize,
        encoded_bytes: i64,
        result: Option<BatchStamp<'_>>,
    ) -> bool {
        match result {
            None => rows > 64,
            Some(stamp) => {
                &&& rows <= 64
                &&& stamp.binding.agent@ == head.agent@
                &&& stamp.binding.incarnation@ == head.incarnation@
                &&& stamp.binding.last_seq == head.last_seq
                &&& stamp.row_count as int == rows as int
                &&& stamp.encoded_bytes == encoded_bytes
            }
        }
    }
}
