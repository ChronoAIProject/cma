verus! {

pub open spec fn publication_summary_rule(
    revision: u32, digest: &str, published_at: &str, result: &PublishedProfileSummary,
) -> bool {
    result.revision == revision
        && result.digest@ == digest@
        && result.published_at@ == published_at@
}

}
