verus! {

pub open spec fn diff_char_boundary(input: Seq<u8>, end: int) -> bool {
    end == 0 || end == input.len() || (0 < end < input.len() && (input[end] < 0x80 || input[end] > 0xBF))
}

pub open spec fn diff_quota(written: usize) -> int {
    if written <= 16384 { 16384 - (written as int) } else { 0 }
}

pub open spec fn diff_append_rule(input: Seq<u8>, written: usize, plan: DiffAppend) -> bool {
    let quota = diff_quota(written);
    &&& plan.bytes <= input.len()
    &&& plan.bytes <= quota
    &&& diff_char_boundary(input, plan.bytes as int)
    &&& forall|n: int| plan.bytes < n <= input.len() && n <= quota ==> !diff_char_boundary(input, n)
    &&& (plan.truncated <==> plan.bytes < input.len())
}


pub open spec fn diff_line_rule(before: DiffLineCounts, change: DiffLineChange, result: Option<DiffLineCounts>) -> bool {
    let added = before.added as int + if change is Add { 1int } else { 0int };
    let removed = before.removed as int + if change is Remove { 1int } else { 0int };
    &&& (result.is_none() <==> added > u64::MAX || removed > u64::MAX)
    &&& (result.is_some() ==> result.unwrap().added == added && result.unwrap().removed == removed)
}


pub open spec fn diff_report_mode_rule<T>(files: Seq<(T, FileDiffCounts)>, mode: DiffReportMode) -> bool {
    &&& (mode is Empty <==> files.len() == 0)
    &&& (mode is Incomplete <==> exists|n: int| 0 <= n < files.len() && !(#[trigger] files[n].1.exact))
}


pub open spec fn diff_counts_through<T>(files: Seq<(T, FileDiffCounts)>, end: int) -> (int, int)
    decreases end
{
    if end <= 0 || end > files.len() {
        (0, 0)
    } else {
        let (added, removed) = diff_counts_through(files, end - 1);
        let next = files[end - 1].1.lines;
        (added + next.added, removed + next.removed)
    }
}

pub open spec fn diff_counts_fit<T>(files: Seq<(T, FileDiffCounts)>, end: int) -> bool {
    let (added, removed) = diff_counts_through(files, end);
    added <= u64::MAX && removed <= u64::MAX
}

pub open spec fn diff_total_lines_rule<T>(files: Seq<(T, FileDiffCounts)>, total: Option<DiffLineCounts>) -> bool {
    &&& (total.is_some() <==> forall|n: int| 0 <= n <= files.len() ==> #[trigger] diff_counts_fit(files, n))
    &&& (total.is_some() ==> (total.unwrap().added as int, total.unwrap().removed as int) == diff_counts_through(files, files.len() as int))
}

}
