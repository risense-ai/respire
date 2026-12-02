//! Loopback-only HTTP lifecycle management for LAN authentication tokens.
use super::{http_error, lan_auth, response, single_header, Denied};
use axum::{
    http::{header, request::Parts, HeaderMap, HeaderValue, Method, StatusCode},
    response::{IntoResponse, Response},
};
use serde_json::json;
use std::net::SocketAddr;

fn extract_lan_token(headers: &HeaderMap) -> Result<&str, Denied> {
    let auth = single_header(headers, "authorization").map_err(|_| Denied::Token)?;
    let custom = single_header(headers, "x-respire-token").map_err(|_| Denied::Token)?;
    let bearer = auth
        .map(|value| {
            value
                .split_once(' ')
                .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("Bearer"))
                .map(|(_, token)| token)
                .ok_or(Denied::Token)
        })
        .transpose()?;
    if matches!((bearer, custom), (Some(a), Some(b)) if !lan_auth::constant_time_eq_str(a, b)) {
        return Err(Denied::Token);
    }
    bearer.or(custom).ok_or(Denied::Token)
}

fn authorize_headers(headers: &HeaderMap, local: SocketAddr, loopback: bool) -> Result<(), Denied> {
    let host = single_header(headers, "host")
        .map_err(|_| Denied::Host)?
        .ok_or(Denied::Host)?;
    let origin = format!("http://{local}");
    if host.trim() != host
        || host.is_empty()
        || !crate::net_rpc::origin_ok_strict(
            &format!("http://{}", host.to_ascii_lowercase()),
            &origin,
            loopback,
        )
    {
        return Err(Denied::Host);
    }
    let supplied = single_header(headers, "origin").map_err(|_| Denied::Origin)?;
    if (!loopback && supplied.is_some_and(|value| value.is_empty() || value.trim() != value))
        || !crate::net_rpc::origin_ok_strict(supplied.unwrap_or_default(), &origin, loopback)
    {
        return Err(Denied::Origin);
    }
    Ok(())
}

pub(crate) fn authorize_headers_parts(
    parts: &Parts,
    peer: SocketAddr,
    local: SocketAddr,
    allow_lan: bool,
) -> Result<Option<String>, Denied> {
    let loopback = peer.ip().is_loopback();
    if !loopback && !allow_lan {
        return Err(Denied::Token);
    }
    authorize_headers(&parts.headers, local, loopback)?;
    if loopback {
        Ok(None)
    } else {
        extract_lan_token(&parts.headers).map(|token| Some(token.to_owned()))
    }
}

pub(super) fn denied_response(denied: Denied) -> Response {
    match denied {
        Denied::Host => http_error(403, "forbidden host"),
        Denied::Origin => http_error(403, "forbidden origin"),
        Denied::Token => http_error(401, "unauthorized"),
    }
}

pub(super) fn with_no_store(mut resp: Response) -> Response {
    resp.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

pub(super) fn token_route(method: &Method, path: &str) -> Option<bool> {
    if *method == Method::POST && path == "/api/runtime/lan-token/reset" {
        Some(true)
    } else if *method == Method::DELETE && path == "/api/runtime/lan-token" {
        Some(false)
    } else {
        None
    }
}

pub(super) fn admit_token_route(peer: SocketAddr, headers: &HeaderMap) -> Option<Response> {
    if !peer.ip().is_loopback() {
        Some(with_no_store(http_error(403, "loopback required")))
    } else if headers.contains_key(header::ORIGIN) || headers.contains_key(header::COOKIE) {
        Some(with_no_store(http_error(403, "forbidden browser credentials")))
    } else {
        None
    }
}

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
    let resp = if !local_bearer_matches(headers, expected.as_deref().map(str::trim)) {
        http_error(401, "unauthorized")
    } else if !body.is_empty()
        && !serde_json::from_slice::<serde_json::Value>(body)
            .is_ok_and(|value| value.as_object().is_some_and(|fields| fields.is_empty()))
    {
        http_error(400, "invalid LAN token request")
    } else {
        match if reset {
            lan_auth::reset_lan_token().map(Some)
        } else {
            lan_auth::revoke_lan_token().map(|()| None)
        } {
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
    with_no_store(resp)
}
