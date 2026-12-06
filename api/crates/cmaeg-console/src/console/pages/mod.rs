//! Pure server-rendered console HTML. Callers supply authorized views and
//! the stylesheet; the host owns responses, security headers and all I/O.

pub mod banners;
pub mod channel;
pub mod channels;
pub mod consumers;
pub mod detach;
pub mod forms;
mod html;
pub mod layout;
pub mod navigation;
pub mod overview;
pub mod routing;
pub mod signin;
pub mod sources;
#[cfg(test)]
mod test_support;

pub use html::escape;

/// Pure surrounding document chrome: `(prefix, suffix)` receiving no page body.
pub fn document_chrome(
    style: &str,
    title: &str,
    head: &str,
    account: &str,
) -> (String, &'static str) {
    (
        format!(
            "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\"><meta name=\"robots\" content=\"noindex\">{head}<title>{} · CMA Event Gateway</title><style>{style}</style></head><body><header><span class=\"brand\">CMA Event Gateway console</span>{account}</header><main>",
            escape(title)
        ),
        "</main></body></html>",
    )
}

/// One complete page. `head` (extra head elements), `account` (the header's
/// right side) and `body` are markup the caller built from escaped values.
pub fn document(style: &str, title: &str, head: &str, account: &str, body: &str) -> String {
    let (prefix, suffix) = document_chrome(style, title, head, account);
    format!("{prefix}{body}{suffix}")
}

/// A table with `headers` and rows of `<td>` markup the caller escaped.
pub fn table(headers: &[&str], rows: &[String]) -> String {
    let head: String = headers
        .iter()
        .map(|header| format!("<th>{}</th>", escape(header)))
        .collect();
    let body: String = rows.iter().map(|row| format!("<tr>{row}</tr>")).collect();
    format!("<div class=\"scroll\"><table><thead><tr>{head}</tr></thead><tbody>{body}</tbody></table></div>")
}

/// A definition list of fixed terms and values the caller escaped.
pub fn facts(items: &[(&str, String)]) -> String {
    let rows: String = items
        .iter()
        .map(|(term, value)| format!("<dt>{}</dt><dd>{value}</dd>", escape(term)))
        .collect();
    format!("<dl class=\"facts\">{rows}</dl>")
}

/// `value` escaped, or a dash when absent.
pub fn or_dash(value: Option<&str>) -> String {
    value.map_or_else(|| "—".to_owned(), escape)
}

/// A moment as the console shows it: RFC 3339 in UTC, to the second.
pub fn when(at: time::OffsetDateTime) -> String {
    at.to_offset(time::UtcOffset::UTC)
        .replace_nanosecond(0)
        .unwrap_or(at)
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap_or_else(|_| "—".to_owned())
}

/// A hidden CSRF field and a submit button posting to a same-origin path.
pub fn post_button(action: &str, csrf: &str, label: &str, class: &str) -> String {
    format!(
        "<form class=\"inline\" method=\"post\" action=\"{}\"><input type=\"hidden\" name=\"csrf\" value=\"{}\"><button type=\"submit\" class=\"{}\">{}</button></form>",
        escape(action),
        escape(csrf),
        escape(class),
        escape(label)
    )
}
