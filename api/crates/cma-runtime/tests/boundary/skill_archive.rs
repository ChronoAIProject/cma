use cma_runtime::skill_archive::*;

#[test]
fn skill_archive_boundaries() {
    assert!(!cache_parent(Some((true, true))));
    assert!(!cache_unchanged(None, b""));
    assert!(!archive_append(usize::MAX, 1));
    assert_eq!(expanded_length(u64::MAX, 1), None);
    assert_eq!(expanded_length(268435456, 0), Some(268435456));
    assert!(!checksum_text(&[97;63]));
    assert!(checksum_text(&[102;64]));
    assert!(!proxy_host(ProxyAddress::Unparsed));
    assert!(!proxy_host(ProxyAddress::V6(2)));
    assert!(proxy_host(ProxyAddress::V4(0x7f000000)));
    assert_eq!(cache_parent(Some((true, false))), true);
    assert_eq!(cache_parent(None), false);
    assert_eq!(cache_target(true, false), true);
    assert_eq!(cache_target(true, true), false);
    assert_eq!(cache_unchanged(Some(b"a"), b"a"), true);
    assert_eq!(cache_unchanged(Some(b"a"), b"ab"), false);
    assert_eq!(cache_readable(true, false, 67108864), true);
    assert_eq!(cache_readable(true, false, 67108865), false);
    assert_eq!(archive_status(299), true);
    assert_eq!(archive_status(300), false);
    assert_eq!(archive_advertised(None), true);
    assert_eq!(archive_advertised(Some(67108865)), false);
    assert_eq!(archive_append(67108863, 1), true);
    assert_eq!(archive_append(67108864, 1), false);
    assert_eq!(proxy_host(ProxyAddress::V4(0x7fffffff)), true);
    assert_eq!(proxy_host(ProxyAddress::V4(0x80000000)), false);
    assert_eq!(proxy_origin("http", ProxyAddress::V6(1), "", None, None, None), true);
    assert_eq!(proxy_origin("http", ProxyAddress::V6(1), "", Some(""), None, None), false);
    assert_eq!(archive_route(b"/a/", b"/a/"), true);
    assert_eq!(archive_route(b"/a", b"/a/"), false);
    assert_eq!(central_entries(4096), true);
    assert_eq!(central_entries(4097), false);
    assert_eq!(archive_entry(false), true);
    assert_eq!(archive_entry(true), false);
    assert_eq!(entry_name(1), true);
    assert_eq!(entry_name(0), false);
    assert_eq!(expanded_length(268435455, 1), Some(268435456u64));
    assert_eq!(expanded_length(268435456, 1), None);
    assert_eq!(checksum_text(&[65u8;64]), true);
    assert_eq!(checksum_text(&[65u8;63]), false);
}
