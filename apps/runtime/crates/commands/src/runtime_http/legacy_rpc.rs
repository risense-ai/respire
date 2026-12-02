//! Frozen legacy HTTP transport for the existing command dispatcher.
use super::response;
use axum::{body::Bytes, response::Response};
use serde::Deserialize;
use serde_json::json;
use std::net::SocketAddr;

const LOOPBACK_REQUIRED: &[u8] = br#"{"error":"loopback required"}"#;

#[derive(Deserialize)]
struct MethodOnly {
    method: String,
}

fn requires_loopback(bytes: &[u8], peer: SocketAddr) -> bool {
    use respire_protocol::core_config::{APPLY_METHOD, READ_METHOD, VALIDATE_METHOD};

    !peer.ip().is_loopback()
        && serde_json::from_slice::<MethodOnly>(bytes).is_ok_and(|request| {
            matches!(
                request.method.as_str(),
                "runtime.stop" | READ_METHOD | VALIDATE_METHOD | APPLY_METHOD
            )
        })
}

pub(super) fn matches(method: &tiny_http::Method, path: &str) -> bool {
    method == &tiny_http::Method::Post && matches!(path, "/rpc" | "/api/rpc")
}

pub(super) async fn deferred_for_peer(
    bytes: Bytes,
    peer: SocketAddr,
    lan_fp: Option<[u8; 32]>,
) -> Response {
    if requires_loopback(&bytes, peer) {
        return response(
            403,
            "application/json; charset=utf-8",
            LOOPBACK_REQUIRED.to_vec(),
        );
    }
    let (send, receive) = tokio::sync::oneshot::channel();
    // The completion callback only sends an in-memory result. Hyper owns
    // response ordering and all socket backpressure in its async task.
    // Admission may wait for a business gate; never block a network worker.
    match tokio::task::spawn_blocking(move || {
        if lan_fp.is_some_and(|fp| !super::lan_auth::lan_record_is_current(&fp)) {
            return Err(None);
        }
        crate::rpc_serve::handle_http_rpc_deferred(&bytes, move |value| {
            let _ = send.send(value);
        })
        .map_err(Some)
    })
    .await
    {
        Ok(Ok(())) => {}
        Ok(Err(None)) => {
            return response(
                401,
                "application/json; charset=utf-8",
                b"{\"error\":\"unauthorized\"}".to_vec(),
            )
        }
        Ok(Err(Some(error))) => {
            return response(
                400,
                "application/json",
                json!({"error": error.to_string()}).to_string().into_bytes(),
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
