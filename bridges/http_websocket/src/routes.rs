//! Fixed HTTP/WebSocket route composition for the reconnectable Web transport.
//!
//! Product hosts inject authenticated handlers and state. This module owns the
//! public transport paths, method placement, request-body bounds, fallback, and
//! browser-wide response protection without learning product command semantics.

use axum::{
    extract::DefaultBodyLimit, middleware, response::Response, routing::MethodRouter, Router,
};

use crate::apply_browser_security_headers;

/// Product handlers for Timem's reconnectable browser transport.
///
/// Authentication, snapshots, uploads, and WebSocket command semantics remain
/// in the product host. Keeping the handlers as `MethodRouter`s avoids forcing
/// product state or handler argument types into the Bridge contract.
pub struct BrowserRouteHandlers<S> {
    pub health: MethodRouter<S>,
    pub snapshot: MethodRouter<S>,
    pub attach_sessions: MethodRouter<S>,
    pub artifact: MethodRouter<S>,
    pub upload: MethodRouter<S>,
    pub performance_trace: MethodRouter<S>,
    pub debug_browse: MethodRouter<S>,
    pub file_preview_link: MethodRouter<S>,
    pub file_preview: MethodRouter<S>,
    pub debug_reset_statistics: MethodRouter<S>,
    pub debug_stats_version: MethodRouter<S>,
    pub upgrade_status: MethodRouter<S>,
    pub upgrade_check: MethodRouter<S>,
    pub upgrade_apply: MethodRouter<S>,
    pub upgrade_restart: MethodRouter<S>,
    /// Optional external Agent surface. The product host decides whether it
    /// is enabled; the Bridge only owns paths, methods and body bounds.
    pub external_access: MethodRouter<S>,
    /// Claim a startup offer or restore one selected binding.
    pub external_access_recovery: MethodRouter<S>,
    /// Probe one Feishu bot App ID through the local lark-cli; changes nothing.
    pub external_access_probe: MethodRouter<S>,
    pub external_access_groups: MethodRouter<S>,
    pub agent_status: MethodRouter<S>,
    pub agent_submit: MethodRouter<S>,
    pub agent_result: MethodRouter<S>,
    pub agent_recent: MethodRouter<S>,
    pub websocket: MethodRouter<S>,
    pub static_assets: MethodRouter<S>,
}

/// Builds the fixed HTTP/WebSocket route table around product-provided handlers.
///
/// `max_request_bytes` is the global hard bound. A smaller bound remains on the
/// performance endpoint because it accepts telemetry rather than file bytes.
pub fn build_browser_router<S>(
    state: S,
    handlers: BrowserRouteHandlers<S>,
    max_request_bytes: usize,
    max_performance_trace_bytes: usize,
    max_agent_request_bytes: usize,
    max_external_access_bytes: usize,
) -> Router
where
    S: Clone + Send + Sync + 'static,
{
    Router::new()
        .route("/api/health", handlers.health)
        .route("/api/snapshot", handlers.snapshot)
        .route("/api/attach/sessions", handlers.attach_sessions)
        .route("/api/artifact", handlers.artifact)
        .route("/api/upload", handlers.upload)
        .route("/api/debug-browse", handlers.debug_browse)
        .route("/api/file-preview-links", handlers.file_preview_link)
        .route("/api/file-preview/:ticket", handlers.file_preview)
        .route("/api/debug/reset", handlers.debug_reset_statistics)
        .route("/api/debug/stats-version", handlers.debug_stats_version)
        .route("/api/upgrade/status", handlers.upgrade_status)
        .route("/api/upgrade/check", handlers.upgrade_check)
        .route("/api/upgrade/apply", handlers.upgrade_apply)
        .route("/api/upgrade/restart", handlers.upgrade_restart)
        .route(
            "/api/performance-trace",
            handlers
                .performance_trace
                .layer(DefaultBodyLimit::max(max_performance_trace_bytes)),
        )
        .route(
            "/api/external-access-recovery",
            handlers
                .external_access_recovery
                .layer(DefaultBodyLimit::max(4096)),
        )
        .route(
            "/api/external-access/:session_id",
            handlers
                .external_access
                .layer(DefaultBodyLimit::max(max_external_access_bytes)),
        )
        .route(
            "/api/external-access/:session_id/feishu/groups",
            handlers
                .external_access_groups
                .layer(DefaultBodyLimit::max(4096)),
        )
        .route(
            "/api/external-access/:session_id/feishu/probe",
            handlers
                .external_access_probe
                .layer(DefaultBodyLimit::max(4096)),
        )
        .route(
            "/api/agent/v1/sessions/:session_id/status",
            handlers.agent_status,
        )
        .route(
            "/api/agent/v1/sessions/:session_id/requests",
            handlers
                .agent_submit
                .layer(DefaultBodyLimit::max(max_agent_request_bytes)),
        )
        .route(
            "/api/agent/v1/sessions/:session_id/requests/:request_id",
            handlers.agent_result,
        )
        .route(
            "/api/agent/v1/sessions/:session_id/outputs",
            handlers.agent_recent,
        )
        .route("/ws", handlers.websocket)
        .route("/", handlers.static_assets.clone())
        .route("/*path", handlers.static_assets)
        .layer(DefaultBodyLimit::max(max_request_bytes))
        .layer(middleware::map_response(
            |mut response: Response| async move {
                apply_browser_security_headers(&mut response);
                response
            },
        ))
        .with_state(state)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        body::{to_bytes, Body, Bytes},
        http::{header, Request, StatusCode},
        response::IntoResponse,
        routing::{get, post},
    };
    use tower::ServiceExt;

    fn handlers() -> BrowserRouteHandlers<()> {
        BrowserRouteHandlers {
            health: get(|| async { "health" }),
            snapshot: get(|| async { "snapshot" }),
            attach_sessions: get(|| async { "attach_sessions" }),
            artifact: get(|| async { "artifact" }),
            upload: post(|_: Bytes| async { "upload" }),
            performance_trace: post(|| async { StatusCode::NO_CONTENT }),
            debug_browse: get(|| async { "debug_browse" }),
            file_preview_link: post(|| async { "file_preview_link" }),
            file_preview: get(|| async { "file_preview" }),
            debug_reset_statistics: post(|| async { "debug_reset_statistics" }),
            debug_stats_version: get(|| async { "debug_stats_version" }),
            upgrade_status: get(|| async { "upgrade_status" }),
            upgrade_check: post(|| async { "upgrade_check" }),
            upgrade_apply: post(|| async { "upgrade_apply" }),
            upgrade_restart: post(|| async { "upgrade_restart" }),
            // Reads the body so the route's own DefaultBodyLimit is enforced,
            // as the real Json extractor does.
            external_access: get(|| async { "external_access" })
                .put(|_: Bytes| async { "external_access" }),
            external_access_recovery: post(|_: Bytes| async { "external_access_recovery" }),
            external_access_probe: post(|_: Bytes| async { "external_access_probe" }),
            external_access_groups: post(|_: Bytes| async { "external_access_groups" }),
            agent_status: get(|| async { "agent_status" }),
            agent_submit: post(|_: Bytes| async { "agent_submit" }),
            agent_result: get(|| async { "agent_result" }),
            agent_recent: get(|| async { "agent_recent" }),
            websocket: get(|| async { "websocket" }),
            static_assets: get(|request: Request<Body>| async move {
                format!("asset:{}", request.uri().path()).into_response()
            }),
        }
    }

    async fn body(response: Response) -> String {
        String::from_utf8(
            to_bytes(response.into_body(), 1024)
                .await
                .expect("bounded response body")
                .to_vec(),
        )
        .expect("utf-8 response")
    }

    #[tokio::test]
    async fn fixed_routes_dispatch_only_the_expected_http_methods() {
        let router = build_browser_router((), handlers(), 1024, 64, 64, 4096);

        for (path, expected) in [
            ("/api/health", "health"),
            ("/api/attach/sessions", "attach_sessions"),
            ("/api/artifact", "artifact"),
            ("/api/snapshot", "snapshot"),
            ("/api/upgrade/status", "upgrade_status"),
            ("/api/file-preview/ticket_1", "file_preview"),
            ("/api/agent/v1/sessions/session_a/status", "agent_status"),
            (
                "/api/agent/v1/sessions/session_a/requests/request_a",
                "agent_result",
            ),
            ("/api/agent/v1/sessions/session_a/outputs", "agent_recent"),
            ("/ws", "websocket"),
            ("/unknown", "asset:/unknown"),
        ] {
            let response = router
                .clone()
                .oneshot(Request::get(path).body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            assert_eq!(body(response).await, expected);
        }

        let response = router
            .clone()
            .oneshot(Request::post("/api/health").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::METHOD_NOT_ALLOWED);

        // Preview tickets are GET-only; issuing a ticket is POST-only.
        let response = router
            .clone()
            .oneshot(
                Request::post("/api/file-preview/issued")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::METHOD_NOT_ALLOWED);
        let response = router
            .clone()
            .oneshot(
                Request::post("/api/file-preview-links")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(body(response).await, "file_preview_link");
        let response = router
            .clone()
            .oneshot(
                Request::get("/api/file-preview-links")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::METHOD_NOT_ALLOWED);

        // Upgrade control endpoints are POST-only besides the status probe.
        for (path, expected) in [
            ("/api/external-access-recovery", "external_access_recovery"),
            (
                "/api/external-access/s1/feishu/groups",
                "external_access_groups",
            ),
            ("/api/upgrade/check", "upgrade_check"),
            ("/api/upgrade/apply", "upgrade_apply"),
            ("/api/upgrade/restart", "upgrade_restart"),
        ] {
            let response = router
                .clone()
                .oneshot(Request::post(path).body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            assert_eq!(body(response).await, expected);

            let response = router
                .clone()
                .oneshot(Request::get(path).body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::METHOD_NOT_ALLOWED);
        }
    }

    #[tokio::test]
    async fn external_access_put_uses_its_own_binding_budget_bound() {
        // The settings PUT carries `previous` and the new list, each up to the
        // binding byte budget, so its bound is derived from that budget rather
        // than the small fixed limit of the probe and recovery routes.
        // The global request bound is the ceiling every route lives under;
        // the settings route's own bound may be at most that.
        let router = build_browser_router((), handlers(), 64 * 1024, 4, 8, 64 * 1024);
        let ok = router
            .clone()
            .oneshot(
                Request::put("/api/external-access/s1")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from("x".repeat(4097)))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_ne!(
            ok.status(),
            StatusCode::PAYLOAD_TOO_LARGE,
            "a multi-binding settings body above 4096 bytes is accepted"
        );
        let oversized = router
            .oneshot(
                Request::put("/api/external-access/s1")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from("x".repeat(64 * 1024 + 1)))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(oversized.status(), StatusCode::PAYLOAD_TOO_LARGE);
        // The route's own limit replaces the router-wide default for this
        // route (axum keeps the innermost DefaultBodyLimit), so the value
        // the Host passes must be bounded by itself: the caller derives it
        // from the binding byte budget, never from an unbounded request cap.
        let exact = build_browser_router((), handlers(), 64 * 1024, 4, 8, 64 * 1024)
            .oneshot(
                Request::put("/api/external-access/s1")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from("x".repeat(64 * 1024)))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_ne!(
            exact.status(),
            StatusCode::PAYLOAD_TOO_LARGE,
            "a body exactly at the bound is accepted"
        );
        for path in [
            "/api/external-access/s1/feishu/probe",
            "/api/external-access/s1/feishu/groups",
        ] {
            let oversized = build_browser_router((), handlers(), 64 * 1024, 4, 8, 64 * 1024)
                .oneshot(
                    Request::post(path)
                        .header(header::CONTENT_TYPE, "application/json")
                        .body(Body::from("x".repeat(4097)))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(oversized.status(), StatusCode::PAYLOAD_TOO_LARGE, "{path}");
        }
    }

    #[tokio::test]
    async fn route_composition_applies_bounds_and_browser_security_headers() {
        let router = build_browser_router((), handlers(), 8, 4, 8, 32);
        let oversized = router
            .clone()
            .oneshot(
                Request::post("/api/upload")
                    .header(header::CONTENT_TYPE, "text/plain")
                    .body(Body::from("123456789"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(oversized.status(), StatusCode::PAYLOAD_TOO_LARGE);

        let response = router
            .oneshot(Request::get("/api/health").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        assert_eq!(response.headers()["referrer-policy"], "no-referrer");
    }
}
