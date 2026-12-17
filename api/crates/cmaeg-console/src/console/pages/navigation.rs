//! Same-origin addresses used by console links and forms.

pub const HOME: &str = "/console";
pub const LOGIN: &str = "/console/login";
pub const LOGOUT: &str = "/console/logout";
pub const OWNER: &str = "/console/owner";

/// The explicit sign-in link for a page at `return_to`.
pub fn sign_in_href(return_to: &str) -> String {
    let encoded: String = url::form_urlencoded::byte_serialize(return_to.as_bytes()).collect();
    format!("{LOGIN}?return_to={encoded}")
}
