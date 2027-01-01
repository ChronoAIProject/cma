verus! {
    pub open spec fn writer_head_link_rule<Digest>(
        last_seq: i64,
        previous_seal: Option<Digest>,
        published_seal: Option<Digest>,
        result: HeadLink<Digest>,
    ) -> bool {
        &&& (result.lifetime_count, result.projection_through) == (last_seq, last_seq)
        &&& (published_seal is Some ==> result.previous_seal == published_seal)
        &&& (published_seal is None ==> result.previous_seal == previous_seal)
    }
}
