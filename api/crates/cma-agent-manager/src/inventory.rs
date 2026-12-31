use http::Request;

use crate::inventory_path::inventory_route_path;

/// Select the inventory gate's label for an exact GET or HEAD request.
// formal: core — Classify the request from its exact method and URI path. | inventory_path::inventory_route_path
pub fn inventory_route<B>(request: &Request<B>) -> Option<&'static str> {
    let method = request.method().as_str();
    let path = request.uri().path();
    inventory_route_path(method, path)
}
