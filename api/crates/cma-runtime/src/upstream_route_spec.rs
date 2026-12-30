use crate::admission::github_route_rule;
use crate::enforcement::{matches_at, platform_service_rule, same_bytes};
use crate::proxy_path::{percent_present_rule, unsafe_path_rule};
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn leading_slashes_rule(path: Seq<u8>, offset: int) -> bool {
    &&& 0 <= offset <= path.len()
    &&& forall |i: int| 0 <= i < offset ==> #[trigger] path[i] == b'/'
    &&& offset < path.len() ==> path[offset] != b'/'
}

pub open spec fn selector_end_rule(path: Seq<u8>, start: int, end: int) -> bool {
    &&& start <= end <= path.len()
    &&& forall |i: int| start <= i < end ==> #[trigger] path[i] != b'/'
    &&& end < path.len() ==> path[end] == b'/'
}

pub open spec fn proxy_prefix_len(path: Seq<u8>, offset: int) -> int {
    if matches_at(path, b"api/v1/proxy/"@, offset) { 13 }
    else if matches_at(path, b"proxy/"@, offset) { 6 }
    else { 0 }
}

pub open spec fn platform_path_rule(path: &str, query: Option<&str>, result: PlatformPath<'_>) -> bool {
    let bytes = path.spec_bytes();
    if unsafe_path_rule(bytes, true) {
        result is Ordinary
    } else {
        exists |leading: int| #[trigger] leading_slashes_rule(bytes, leading) && {
            let prefix = proxy_prefix_len(bytes, leading);
            let content = leading + prefix;
            let named = matches_at(bytes, b"s/"@, content);
            let start = content + if named { 2int } else { 0int };
            &&& result is Ordinary <==> prefix == 0 && !percent_present_rule(bytes, true)
            &&& result is Unproved <==> prefix == 0 && percent_present_rule(bytes, true)
            &&& result is Selected <==> prefix > 0
            &&& result matches PlatformPath::Selected { named: actual, selector, suffix, query: carried }
                ==> actual == named && carried == query && {
                    let end = start + selector@.len();
                    &&& selector_end_rule(bytes, start, end)
                    &&& selector@ == bytes.subrange(start, end)
                    &&& suffix@ == bytes.skip(if end < bytes.len() { end + 1 } else { end })
                }
        }
    }
}

pub open spec fn matches_platform_row(selector: Seq<u8>, named: bool, row: PlatformService<'_>) -> bool {
    if named {
        same_bytes(selector, row.slug.spec_bytes())
    } else {
        same_bytes(selector, row.service_id.spec_bytes())
            || (row.catalog matches Some(catalog) && same_bytes(selector, catalog.spec_bytes()))
    }
}

pub open spec fn unique_platform_row(
    selector: Seq<u8>, named: bool, services: Seq<PlatformService<'_>>, i: int,
) -> bool {
    &&& 0 <= i < services.len()
    &&& matches_platform_row(selector, named, services[i])
    &&& forall |j: int| 0 <= j < services.len() && i != j
        ==> !matches_platform_row(selector, named, #[trigger] services[j])
}

pub open spec fn platform_selection_rule(
    selector: &[u8], named: bool, github: (&str, &str), services: &[PlatformService<'_>],
    result: Option<PlatformSelection<'_>>,
) -> bool {
    let selected_github = github_route_rule(selector@, named, github.0.spec_bytes(), github.1.spec_bytes(), true);
    if selected_github {
        result matches Some(selected) && selected.path_prefix@ == b"/api/v1/proxy/"@
            && selected.identity == github.0 && selected.service_id == github.1
    } else {
        &&& result is Some <==> (exists |i: int| #[trigger] unique_platform_row(selector@, named, services@, i))
        &&& result matches Some(selected) ==> (exists |i: int|
            #[trigger] unique_platform_row(selector@, named, services@, i) && {
            let row = services@[i];
            &&& selected.service_id == row.service_id
            &&& row.catalog matches Some(catalog) ==> selected.identity == catalog
                && selected.path_prefix@ == b"/api/v1/proxy/"@
            &&& row.catalog is None ==> selected.identity == row.slug
                && selected.path_prefix@ == b"/api/v1/proxy/s/"@
        })
    }
}

pub open spec fn platform_endpoint_rule(
    base: &[u8], selected: &PlatformSelection<'_>, suffix: &[u8], query: Option<&[u8]>,
    result: &(Vec<u8>, Vec<u8>),
) -> bool {
    &&& result.0@ == base@ + selected.path_prefix@ + selected.identity.spec_bytes()
    &&& result.1@ == (seq![b'/'] + suffix@) + (match query {
        Some(query) => seq![b'?'] + query@,
        None => Seq::empty(),
    })
}

pub open spec fn managed_query_pair_rule(
    keys: &[&[u8]], service_id: &str, result: Option<(&str, &str)>,
) -> bool {
    &&& result is None <==> (exists |i: int| 0 <= i < keys@.len()
        && same_bytes(#[trigger] keys@[i]@, b"_nyxid_via"@))
    &&& result matches Some(pair) ==> pair == ("_nyxid_via", service_id)
}

}
