use cma_conversation_domain::*;

#[test]
fn title_markdown_edges_retain_original_precedence() {
    assert_eq!(
        sanitized_title("▪ “Ship it” ###\nignored", 50),
        Some("Ship it".to_owned())
    );
    assert_eq!(
        sanitized_title("####### Heading", 50),
        Some("####### Heading".to_owned())
    );
    assert_eq!(sanitized_title("##", 50), None);
    assert_eq!(sanitized_title("界 text", 1), Some("界".to_owned()));
    assert_eq!(sanitized_title("a", 0), None);
}

#[test]
fn title_line_break_contract() {
    let lf = title_line_break('\n');
    let cr = title_line_break('\r');
    let tab = title_line_break('\t');
    assert!(lf && cr && !tab);
}

#[test]
fn title_control_contract() {
    let start = title_control('\u{0000}');
    let end = title_control('\u{009f}');
    let ordinary = title_control('\u{00a0}');
    assert!(start && end && !ordinary);
}

#[test]
fn title_hash_contract() {
    let hash = title_hash('#');
    let ordinary = title_hash('★');
    assert!(hash && !ordinary);
}

#[test]
fn title_stable_contract() {
    let same = title_stable("标题", "标题");
    let changed = title_stable("标题", "题");
    assert!(same && !changed);
}

#[test]
fn title_markdown_prefix_contract() {
    let heading = title_markdown_prefix(6, Some(' '), Some('#'), Some('#'));
    let too_many = title_markdown_prefix(7, Some(' '), Some('#'), Some('#'));
    let bullet = title_markdown_prefix(0, Some('•'), Some('•'), Some(' '));
    let joined = title_markdown_prefix(0, Some('-'), Some('-'), Some('x'));
    assert!(heading == Some(6) && too_many == None && bullet == Some(3) && joined == None);
}

#[test]
fn title_markdown_suffix_contract() {
    let suffix = title_markdown_suffix(8, 3, Some(' '));
    let joined = title_markdown_suffix(8, 3, Some('x'));
    let oversize = title_markdown_suffix(2, 3, Some(' '));
    assert!(suffix == Some(5) && joined == None && oversize == None);
}

#[test]
fn title_wrapper_bounds_contract() {
    let exact = title_wrapper_bounds('“', '”', 7);
    let wrong = title_wrapper_bounds('“', ')', 7);
    let missing = title_wrapper_bounds('“', '”', 2);
    assert!(exact == Some((3, 7)) && wrong == None && missing == None);
}
