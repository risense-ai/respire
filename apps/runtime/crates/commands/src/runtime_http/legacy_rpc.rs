//! Frozen legacy HTTP transport for the existing command dispatcher.
use super::response;
use anyhow::Context;
use axum::{body::Bytes, response::Response};
use serde_json::json;
use std::net::SocketAddr;

const LOOPBACK_REQUIRED: &[u8] = br#"{"error":"loopback required"}"#;

enum DeferredOutcome {
    Accepted,
    Unauthorized,
    LoopbackRequired,
    Invalid(String),
}

fn is_loopback_only_method(method: &str) -> bool {
    use respire_protocol::core_config::{APPLY_METHOD, READ_METHOD, VALIDATE_METHOD};

    matches!(
        method,
        "runtime.stop" | "cli.exec" | "model.configure" | READ_METHOD | VALIDATE_METHOD | APPLY_METHOD
    )
}

pub(super) fn matches(method: &tiny_http::Method, path: &str) -> bool {
    method == &tiny_http::Method::Post && matches!(path, "/rpc" | "/api/rpc")
}

pub(super) async fn deferred_for_peer(
    bytes: Bytes,
    peer: SocketAddr,
    lan_fp: Option<[u8; 32]>,
) -> Response {
    let (send, receive) = tokio::sync::oneshot::channel();
    // The completion callback only sends an in-memory result. Hyper owns
    // response ordering and all socket backpressure in its async task.
    // Admission may wait for a business gate; never block a network worker.
    let outcome = tokio::task::spawn_blocking(move || {
        if lan_fp.is_some_and(|fp| !super::lan_auth::lan_record_is_current(&fp)) {
            return DeferredOutcome::Unauthorized;
        }
        let request: respire_protocol::RpcRequest = match serde_json::from_slice(&bytes)
            .context("rpc body is not JSON")
        {
            Ok(request) => request,
            Err(error) => return DeferredOutcome::Invalid(error.to_string()),
        };
        if !peer.ip().is_loopback() && is_loopback_only_method(&request.method) {
            return DeferredOutcome::LoopbackRequired;
        }
        match crate::rpc_serve::handle_parsed_http_rpc_deferred(request, lan_fp, move |value| {
            let _ = send.send(value);
        }) {
            Ok(true) => DeferredOutcome::Accepted,
            Ok(false) => DeferredOutcome::Unauthorized,
            Err(error) => DeferredOutcome::Invalid(error.to_string()),
        }
    })
    .await;
    match outcome {
        Ok(DeferredOutcome::Accepted) => {}
        Ok(DeferredOutcome::Unauthorized) => {
            return response(
                401,
                "application/json; charset=utf-8",
                b"{\"error\":\"unauthorized\"}".to_vec(),
            )
        }
        Ok(DeferredOutcome::LoopbackRequired) => {
            return response(
                403,
                "application/json; charset=utf-8",
                LOOPBACK_REQUIRED.to_vec(),
            )
        }
        Ok(DeferredOutcome::Invalid(error)) => {
            return response(
                400,
                "application/json",
                json!({"error": error}).to_string().into_bytes(),
            )
        }
        Err(_) => {
            return response(
                503,
                "application/json",
                b"{\"error\":\"runtime admission unavailable\"}".to_vec(),
            )
        }
    }
    match receive.await {
        Ok(value) => response(
            200,
            "application/json; charset=utf-8",
            serde_json::to_vec(&value).unwrap_or_default(),
        ),
        Err(_) => response(
            503,
            "application/json",
            b"{\"error\":\"runtime reply unavailable\"}".to_vec(),
        ),
    }
}
