//! Production-router regression for detached recall and independent health.
use super::*;
use crate::runtime_http::v1::{recall_dispatch, rest_dispatch, transport};
use std::time::Instant;

pub(super) const TEST: &str = "runtime_http::v1::operations::tests::recall_health_tests::recall_keeps_health_and_status_responsive";

#[test]
fn recall_keeps_health_and_status_responsive() -> Result<()> {
    production_router_fixture(TEST)
}

pub(super) async fn check(app: &Router) -> Result<()> {
    // The owner fixture has completed its first capability refresh before this warm read.
    json_response(
        request(app, "GET", "/v1/status/light", Some(TOKEN)).await?,
        StatusCode::OK,
    )
    .await?;
    let health = json_response(
        request(app, "GET", "/v1/health", Some(TOKEN)).await?,
        StatusCode::OK,
    )
    .await?;
    assert!(health["capabilities"]
        .as_array()
        .is_some_and(|c| c.iter().any(|v| v == "auth.handshake.v1")), "health: {health}");
    for (method, path, body) in [
        (
            "POST",
            "/v1/memories/recall",
            Some(json!({"query":"slow fixture"})),
        ),
        ("GET", "/v1/diary/search?query=slow&mode=hybrid", None),
    ] {
        let entered = recall_dispatch::pause_next()?;
        let mut slow = Box::pin(send(app, method, path, Some(TOKEN), body));
        let started = Instant::now();
        tokio::select! {
            result = &mut slow => anyhow::bail!("recall finished before worker pause: {}", result?.status()),
            result = tokio::time::timeout(WAIT, entered) => { result??; }
        }
        let probes = async {
            for (path, token) in [
                ("/v1/health", None),
                ("/v1/health", Some(TOKEN)),
                ("/v1/status/light", Some(TOKEN)),
            ] {
                let start = Instant::now();
                let value =
                    json_response(request(app, "GET", path, token).await?, StatusCode::OK).await?;
                assert!(
                    start.elapsed() < Duration::from_millis(500),
                    "slow probe: {path}"
                );
                if path == "/v1/health" {
                    assert_eq!(value["capabilities"], health["capabilities"]);
                    assert_eq!(value["status"], "ready");
                    if token.is_some() {
                        assert_eq!(value["account_id"], health["account_id"]);
                    }
                }
            }
            Ok::<_, anyhow::Error>(())
        };
        tokio::select! {
            result = &mut slow => anyhow::bail!("recall finished before concurrent probes: {}", result?.status()),
            result = probes => result?,
        }
        json_response(slow.await?, StatusCode::OK).await?;
        assert!(started.elapsed() >= Duration::from_millis(2500));
    }
    local_space_concurrency_and_logging(app).await?;
    let reservation = crate::rpc_serve::ModelSwitchReservation::reserve(uuid::Uuid::new_v4().to_string())?
        .context("reserve model pause")?;
    let refused = send(app, "POST", "/v1/memories/recall", Some(TOKEN), Some(json!({"query":"paused"}))).await?;
    assert_eq!(refused.status(), StatusCode::SERVICE_UNAVAILABLE);
    drop(reservation);
    stale_scope(app).await?;
    cached_status_ignores_foreground_queue(app).await?;
    commit_unknown().await
}

async fn local_space_concurrency_and_logging(app: &Router) -> Result<()> {
    let local = json_response(send(app, "POST", "/v1/spaces", Some(TOKEN),
        Some(json!({"name":"concurrent recall fixture"}))).await?, StatusCode::CREATED).await?;
    let id = local["id"].as_str().context("local space ID")?.to_owned();
    let path = format!("/v1/spaces/{id}");
    json_response(send(app, "PATCH", &path, Some(TOKEN), Some(json!({"active":true}))).await?, StatusCode::OK).await?;
    let entered = recall_dispatch::pause_next()?;
    let mut slow = Box::pin(send(app, "POST", "/v1/memories/recall", Some(TOKEN),
        Some(json!({"query":"pinned local space"}))));
    tokio::select! {
        result = &mut slow => anyhow::bail!("local recall finished before pause: {}", result?.status()),
        result = tokio::time::timeout(WAIT, entered) => { result??; }
    }
    let probes = async {
        for (path, token) in [("/v1/health", None), ("/v1/health", Some(TOKEN)), ("/v1/status/light", Some(TOKEN))] {
            let start = Instant::now();
            json_response(request(app, "GET", path, token).await?, StatusCode::OK).await?;
            assert!(start.elapsed() < Duration::from_millis(500));
        }
        json_response(send(app, "POST", "/v1/memories/recall", Some(TOKEN),
            Some(json!({"query":"concurrent local recall"}))).await?, StatusCode::OK).await?;
        json_response(send(app, "PATCH", "/v1/spaces/main", Some(TOKEN),
            Some(json!({"active":true}))).await?, StatusCode::OK).await?;
        Ok::<_, anyhow::Error>(())
    };
    tokio::select! {
        result = &mut slow => anyhow::bail!("local recall finished before probes: {}", result?.status()),
        result = probes => result?,
    }
    let result = json_response(slow.await?, StatusCode::OK).await?;
    let (parts, _) = Request::get("/v1/spaces").header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
        .header(header::HOST, BOUND.to_string())
        .body(Body::empty())?.into_parts();
    let scope = transport::authorize(&parts, BOUND, BOUND).await?;
    rest_dispatch::submit(scope, rest_dispatch::Access::Read, move |ctx| {
        assert!(!ctx.store.query_log_rows(100).map_err(|_| transport::unavailable())?
            .iter().any(|row| row.request_id.as_deref() == result["request_id"].as_str()));
        crate::runtime_http::v1::reads::with_memory_store(ctx, Some(id), |store, _| {
            assert!(store.query_log_rows(100).map_err(|_| transport::unavailable())?
                .iter().any(|row| row.request_id.as_deref() == result["request_id"].as_str()));
            Ok(())
        })
    }).await?;
    Ok(())
}

async fn stale_scope(app: &Router) -> Result<()> {
    let stale = json_response(
        request(app, "GET", "/v1/health", Some(TOKEN)).await?,
        StatusCode::OK,
    )
    .await?;
    let (parts, _) = Request::builder()
        .uri("/v1/status/light")
        .header(header::HOST, BOUND.to_string())
        .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
        .body(Body::empty())?
        .into_parts();
    let scope = transport::authorize(&parts, BOUND, BOUND).await?;
    crate::rpc_serve::advance_generation(crate::rpc_worker::global_generation())?;
    assert_eq!(
        transport::with_scope(&scope, || Ok(()))
            .expect_err("old generation rejected")
            .body()["code"],
        "unauthorized"
    );
    let reply = send(
        app,
        "POST",
        "/v1/memories",
        Some(TOKEN),
        Some(
            json!({"content":"stale scope must not write", "expected_scope": {
                "account_id":stale["account_id"], "instance_id":stale["instance_id"],
                "generation":stale["generation"]
            }}),
        ),
    )
    .await?;
    assert!(matches!(
        reply.status(),
        StatusCode::UNAUTHORIZED | StatusCode::CONFLICT
    ));
    assert_eq!(
        request(app, "GET", "/v1/status/light", Some("wrong-bearer"))
            .await?
            .status(),
        StatusCode::UNAUTHORIZED
    );
    Ok(())
}

async fn cached_status_ignores_foreground_queue(app: &Router) -> Result<()> {
    let gate = crate::rpc_worker::shared_exclusive();
    let held = gate.acquire(false);
    let started = Instant::now();
    let reply = request(app, "GET", "/v1/status/light", Some(TOKEN)).await;
    drop(held);
    let status = json_response(reply?, StatusCode::OK).await?;
    assert!(status["snapshot_unix"].is_u64());
    assert!(started.elapsed() < Duration::from_millis(500));
    Ok(())
}

async fn commit_unknown() -> Result<()> {
    use axum::response::IntoResponse;
    let admission = rest_dispatch::Admission::default();
    admission.begin_prepare_for_test();
    assert!(admission.admit());
    let (_sender, receiver) =
        tokio::sync::oneshot::channel::<crate::runtime_http::v1::V1Result<()>>();
    let started = Instant::now() - Duration::from_secs(1);
    let result = rest_dispatch::device_space_publication::await_publication(
        &admission,
        receiver,
        started,
        started,
        Duration::ZERO,
        Duration::ZERO,
        rest_dispatch::memory_write_unknown,
        false,
    )
    .await;
    let problem = json_response(
        result
            .expect_err("admitted publication has no receipt")
            .into_response(),
        StatusCode::CONFLICT,
    )
    .await?;
    assert_eq!(problem["code"], "memory_write_outcome_unknown");
    assert_eq!(problem["phase"], "commit_unknown");
    Ok(())
}
