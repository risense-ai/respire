//! Loopback-only HTTP lifecycle management for LAN authentication tokens.
use super::{http_error, lan_auth, response, single_header};
use axum::{
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
};
use serde_json::json;

pub(super) fn local_bearer_matches(headers: &HeaderMap, expected: Option<&str>) -> bool {
    let bearer = single_header(headers, "authorization")
        .ok()
        .flatten()
        .and_then(|value| value.strip_prefix("Bearer "));
    matches!((bearer, expected), (Some(token), Some(expected))
        if !expected.is_empty() && lan_auth::constant_time_eq_str(token, expected))
}

pub(super) fn manage_lan_token(headers: &HeaderMap, body: &[u8], reset: bool) -> Response {
    // The LAN environment override is not a local management credential.
    let expected = std::fs::read_to_string(crate::net_rpc::token_path()).ok();
    let mut response = if !local_bearer_matches(headers, expected.as_deref().map(str::trim)) {
        http_error(401, "unauthorized")
    } else if !body.is_empty()
        && !serde_json::from_slice::<serde_json::Value>(body)
            .is_ok_and(|value| value.as_object().is_some_and(|fields| fields.is_empty()))
    {
        http_error(400, "invalid LAN token request")
    } else {
        let result = if reset {
            lan_auth::reset_lan_token().map(Some)
        } else {
            lan_auth::revoke_lan_token().map(|()| None)
        };
        match result {
            Ok(Some(token)) => response(
                200,
                "application/json",
                json!({"token":token}).to_string().into_bytes(),
            ),
            Ok(None) => StatusCode::NO_CONTENT.into_response(),
            Err(lan_auth::TokenManageError::ManagedByEnv) => {
                http_error(409, "lan_token_managed_by_env")
            }
            Err(lan_auth::TokenManageError::Internal(error)) => {
                eprintln!("LAN token management failed: {error:#}");
                http_error(500, "lan_token_management_failed")
            }
        }
    };
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}
