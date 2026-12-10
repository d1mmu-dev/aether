//! The Subsonic / OpenSubsonic API, mounted by `aether-server` under `/rest`.

use aether_api::AppState;
use axum::Router;
use axum::middleware::from_fn;

pub mod auth;
pub mod ctx;
pub mod error;
pub mod ids;
pub mod map;
pub mod media;
pub mod now_playing;
pub mod params;
pub mod response;
pub mod routes;

use ctx::SubsonicCtx;

/// The `/rest` routes with their state applied. Mount with `.nest("/rest", router(state))`.
pub fn router(app: AppState) -> Router {
    // Layers added last run first: parameters are parsed before the envelope is rendered, and
    // a kids profile's answer is shaped before that.
    routes::router()
        .layer(axum::middleware::from_fn_with_state(
            app.clone(),
            kids_layer,
        ))
        .layer(from_fn(response::render_layer))
        .layer(from_fn(params::params_layer))
        .with_state(SubsonicCtx::new(app))
}

/// A kids profile's answer (`aether_api::kids`): 70 for a request naming a hidden id, hidden
/// entries dropped from the lists, in XML and JSON alike.
async fn kids_layer(
    axum::extract::State(app): axum::extract::State<AppState>,
    mut request: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    use axum::response::IntoResponse;
    let slot = aether_api::kids::KidsSlot::default();
    request.extensions_mut().insert(slot.clone());
    let uri = request.uri().clone();
    let mut response = next.run(request).await;
    let Some(profile) = slot.profile() else {
        return response;
    };
    let hidden = match app.kids.hidden(&app.pool, profile).await {
        Ok(hidden) => hidden,
        Err(error) => return error::SubsonicError::from(error).into_response(),
    };
    if aether_api::kids::names_hidden(&uri, &hidden) {
        return error::SubsonicError::not_found("Not found").into_response();
    }
    if let Some(response::Answer(Some(node))) =
        response.extensions_mut().get_mut::<response::Answer>()
    {
        node.retain(&|n: &response::Node| {
            ["id", "albumId", "artistId"].iter().any(|key| {
                n.attr_str(key)
                    .is_some_and(|v| aether_api::kids::uuids_in(v).any(|id| hidden.contains(&id)))
            })
        });
    }
    response
}
