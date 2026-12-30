use cma_documents::deliverable_path_policy::{
    deliverable_fallback, deliverable_home_offset, deliverable_path_route, DeliverablePathRoute,
};

const HOME: &[u8] = b"/home/cma/";
const ROOT: &[u8] = b"/home/cma";

#[test]
fn runtime_deliverable_route_preserves_the_exact_primary_suffix() {
    use DeliverablePathRoute::{HomeRelative, RefuseRoot, Relative};

    for input in [b"".as_slice(), b".", b"./", ROOT, HOME] {
        assert_eq!(deliverable_path_route(input, HOME), RefuseRoot);
    }
    assert_eq!(deliverable_path_route(ROOT, b"/home/cma///"), RefuseRoot);
    assert_eq!(
        deliverable_path_route(b"/home/cma/", b"/home/cma///"),
        Relative(0)
    );
    let absolute = "/home/cma/project/résumé.txt".as_bytes();
    let dot_relative = "./résumé.txt".as_bytes();
    assert_eq!(deliverable_home_offset(absolute, HOME), Some(6));
    assert_eq!(deliverable_home_offset(b"/home/cma-extra/p", HOME), None);
    assert_eq!(deliverable_path_route(absolute, HOME), HomeRelative(6));
    assert_eq!(&absolute[6..], "cma/project/résumé.txt".as_bytes());
    assert_eq!(deliverable_path_route(dot_relative, HOME), Relative(2));
    assert_eq!(&dot_relative[2..], "résumé.txt".as_bytes());
    assert_eq!(
        deliverable_path_route(b"cma/project/note.txt", HOME),
        Relative(0)
    );
}

#[test]
fn runtime_deliverable_fallback_requires_missing_unprefixed_input() {
    let worktree = Some(b"cma/worktree".as_slice());
    assert!(deliverable_fallback(b"report.txt", worktree, true));
    assert!(deliverable_fallback(
        b"cma/worktree-other/report.txt",
        worktree,
        true
    ));
    assert!(!deliverable_fallback(
        b"cma/worktree/report.txt",
        worktree,
        true
    ));
    assert!(!deliverable_fallback(b"report.txt", worktree, false));
    assert!(!deliverable_fallback(b"", worktree, true));
    assert!(!deliverable_fallback(b"report.txt", None, true));
}
