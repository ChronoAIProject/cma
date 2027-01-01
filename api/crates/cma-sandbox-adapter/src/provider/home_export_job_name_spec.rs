verus! {

pub open spec fn home_export_job_prefix_rule(digest: Seq<u8>, prefix: Option<&[u8]>) -> bool {
    match prefix {
        None => digest.len() < 48,
        Some(prefix) => digest.len() >= 48 && prefix@ == digest.take(48),
    }
}

}
