use axum::Router;

pub(crate) fn mount(app: Router) -> Router {
    layer1_public::rest::image_manager_retirement::router()
        .route_layer(axum::middleware::from_fn(crate::rest_links))
        .merge(app)
}

#[cfg(test)]
mod tests;
