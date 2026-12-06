//! The signed-in layout: the masked subject, the owner switcher, sign-out,
//! a one-time notice and the main area every channel page fills.
use super::{document_chrome, escape, post_button};
use crate::console::{
    account::{Flash, OrgChoice, OwnerSelection},
    pages::navigation::{LOGOUT, OWNER},
};

pub const PERSONAL: &str = "personal";

pub struct Frame<'a> {
    /// Already masked.
    pub subject: &'a str,
    pub selected: &'a OwnerSelection,
    pub orgs: &'a [OrgChoice],
    pub owner_csrf: &'a str,
    pub logout_csrf: &'a str,
    pub flash: Option<&'a Flash>,
}

/// Pure surrounding signed-in chrome `(prefix, suffix)` receiving no page body.
pub fn chrome(style: &str, frame: &Frame<'_>, title: &str, head: &str) -> (String, &'static str) {
    let account = format!(
        "<div class=\"account\"><span>Signed in as {}</span>{}{}</div>",
        escape(frame.subject),
        switcher(frame),
        post_button(LOGOUT, frame.logout_csrf, "Sign out", "secondary"),
    );
    let notice = frame.flash.map_or_else(String::new, |flash| {
        format!(
            "<p class=\"notice\" role=\"status\">{}</p>",
            escape(&flash_text(flash, frame.orgs))
        )
    });
    let (prefix, suffix) = document_chrome(style, title, head, &account);
    (format!("{prefix}{notice}"), suffix)
}

/// Whose channels a page shows: "your personal account" or the selected
/// organization by name. Unescaped.
pub fn owner_label(selected: &OwnerSelection, orgs: &[OrgChoice]) -> String {
    match selected {
        OwnerSelection::Personal => "your personal account".to_owned(),
        OwnerSelection::Organization(id) => format!("organization {}", org_name(orgs, id)),
    }
}

/// "Personal" plus every organization NyxID listed; only admin ones can be
/// chosen.
fn switcher(frame: &Frame<'_>) -> String {
    let mut options = format!(
        "<option value=\"{PERSONAL}\"{}>Personal</option>",
        selected_attr(matches!(frame.selected, OwnerSelection::Personal))
    );
    let mut listed = false;
    for org in frame.orgs {
        let selected = matches!(frame.selected, OwnerSelection::Organization(id) if *id == org.id);
        listed |= selected;
        if org.admin {
            options.push_str(&format!(
                "<option value=\"{}\"{}>{}</option>",
                escape(&org.id),
                selected_attr(selected),
                escape(&org.name)
            ));
        } else {
            options.push_str(&format!(
                "<option value=\"{}\" disabled>{} (Admin role required)</option>",
                escape(&org.id),
                escape(&org.name)
            ));
        }
    }
    if let (OwnerSelection::Organization(id), false) = (frame.selected, listed) {
        options.push_str(&format!(
            "<option value=\"{}\" selected>{}</option>",
            escape(id),
            escape(id)
        ));
    }
    format!(
        "<form class=\"inline\" method=\"post\" action=\"{OWNER}\"><input type=\"hidden\" name=\"csrf\" value=\"{}\"><label for=\"owner\">Owner</label><select id=\"owner\" name=\"owner\">{options}</select><button type=\"submit\" class=\"secondary\">Switch</button></form>",
        escape(frame.owner_csrf)
    )
}

fn selected_attr(selected: bool) -> &'static str {
    if selected {
        " selected"
    } else {
        ""
    }
}

fn org_name(orgs: &[OrgChoice], id: &str) -> String {
    orgs.iter()
        .find(|org| org.id == id)
        .map_or_else(|| id.to_owned(), |org| org.name.clone())
}

fn flash_text(flash: &Flash, orgs: &[OrgChoice]) -> String {
    match flash {
        Flash::AdminEnded { organization } => format!(
            "Your admin access to {} has ended",
            org_name(orgs, organization)
        ),
        Flash::OwnerRefused => "That owner could not be selected.".to_owned(),
    }
}
