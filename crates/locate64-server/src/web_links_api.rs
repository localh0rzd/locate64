//! Web links (ADR-0016): the Admin's list and, per signed-in viewer, what
//! applies to them. Resolution onto Hits is core's `web_link`.
use crate::access::{Visibility, normalise_path};
use crate::api::{AdminUser, ApiJson, AppState, Shared};
use crate::audit::AuditRecord;
use crate::auth::{AuthUser, Principal, Viewer};
use crate::definitions::check_web_links;
use crate::error::ApiError;
use crate::events::{Audience, ConfigPart};
use crate::store::StoredWebLink;
use axum::extract::State;
use axum::routing::{get, put};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;

pub fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/v1/web-links", get(list))
        .route("/api/v1/web-links/own", put(replace_own))
        .route("/api/v1/admin/web-links", put(replace_admin))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ListBody {
    links: Vec<StoredWebLink>,
}

/// `GET /api/v1/web-links`: the Admin's links, and for a User their own.
/// The Guest gets the Admin's links whose prefix it can see.
async fn list(State(app): Shared, viewer: Viewer) -> Result<Json<Value>, ApiError> {
    crate::task::spawn_blocking(move || match &viewer.principal {
        Principal::User(name) => Ok(json!({
            "admin": app.store.web_links(None)?,
            "own": app.store.web_links(Some(name))?,
        })),
        Principal::Guest => {
            let links = app.store.web_links(None)?;
            let visible = visible_prefixes(&app, viewer.owner(), links)?;
            Ok(json!({"admin": visible}))
        }
    })
    .await
    .map_err(|_| ApiError::internal())?
    .map(Json)
}

/// What a viewer sees of one Database: their visibility and the Database's
/// Roots, as Published paths.
struct Area<'a> {
    visibility: &'a Visibility,
    roots: Vec<String>,
}

impl Area<'_> {
    /// Whether the viewer may know of a link on `prefix` through this
    /// Database: the rules admit it, and it lies in a Root or above one.
    fn concerns(&self, prefix: &str) -> bool {
        let admitted = match self.visibility {
            Visibility::Full => true,
            Visibility::Restricted(rules) => rules.concerns_prefix(prefix),
            // `visibility_of` drops Hidden Databases, so none gets here
            Visibility::Hidden => false,
        };
        admitted
            && self.roots.iter().any(|r| {
                locate64_core::published_subtree_holds(r, prefix)
                    || locate64_core::published_subtree_holds(prefix, r)
            })
    }
}

/// The `links` whose prefix `viewer` may know of: it lies within what the
/// viewer sees of some Database, inside that Database's Roots (or is an
/// ancestor of one, so a link on the share's top reaches whoever sees part
/// of it). A whole-Database grant therefore shows only its own Roots'
/// prefixes, and a deny hides what it covers.
///
/// Known edge: where Roots of another Database overlap and its Exclusions
/// hide a subtree, a link on that subtree's prefix can still be listed (its
/// URL only, no Entries).
fn visible_prefixes(
    app: &AppState,
    viewer: &str,
    links: Vec<StoredWebLink>,
) -> Result<Vec<StoredWebLink>, ApiError> {
    let defs = app.store.database_definitions()?;
    let names: Vec<String> = defs.iter().map(|d| d.name.clone()).collect();
    let visibility = app.visibility_of(viewer, &names)?;
    let areas: Vec<Area> = defs
        .iter()
        .filter_map(|d| {
            let roots = d
                .roots
                .iter()
                .filter_map(|r| normalise_path(&r.published_path).ok())
                .collect();
            Some(Area {
                visibility: visibility.get(&d.name)?,
                roots,
            })
        })
        .collect();
    Ok(links
        .into_iter()
        .filter(|l| areas.iter().any(|a| a.concerns(&l.prefix)))
        .collect())
}

/// Checks `links` and replaces the list of `owner` (`None`: the Admin's),
/// recording the change with `record`. Returns the stored list.
fn replace_list(
    app: &AppState,
    owner: Option<&str>,
    links: &[StoredWebLink],
    record: AuditRecord,
) -> Result<Vec<StoredWebLink>, ApiError> {
    let checked =
        check_web_links(links).map_err(|e| ApiError::invalid_fields("invalid_web_links", e))?;
    app.store.replace_web_links(owner, &checked)?;
    app.config_changed(
        ConfigPart::WebLinks,
        None,
        match owner {
            Some(owner) => Audience::Owners(std::iter::once(owner.to_string()).collect()),
            None => Audience::Everyone,
        },
    );
    app.audit_record(record.detail(format!("{} links", checked.len())));
    Ok(checked)
}

/// `PUT /api/v1/web-links/own`: replaces the signed-in User's own list.
async fn replace_own(
    State(app): Shared,
    user: AuthUser,
    ApiJson(body): ApiJson<ListBody>,
) -> Result<Json<Value>, ApiError> {
    let record = user.record(&app, "web_links.own.change", &user.username);
    let checked = replace_list(&app, Some(&user.username), &body.links, record)?;
    Ok(Json(json!({"own": checked})))
}

/// `PUT /api/v1/admin/web-links`: replaces the Admin's list.
async fn replace_admin(
    State(app): Shared,
    admin: AdminUser,
    ApiJson(body): ApiJson<ListBody>,
) -> Result<Json<Value>, ApiError> {
    let record = admin.record(&app, "web_links.change", "admin");
    let checked = replace_list(&app, None, &body.links, record)?;
    Ok(Json(json!({"admin": checked})))
}
