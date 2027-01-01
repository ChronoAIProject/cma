verus! {

pub open spec fn published_text_rule(published: bool, content: &str, released: Option<&str>) -> bool {
    match released {
        Some(text) => published && text@ == content@,
        None => !published,
    }
}

}
