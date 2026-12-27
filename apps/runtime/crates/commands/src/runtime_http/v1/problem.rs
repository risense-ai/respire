use axum::{
    body::Body,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde_json::json;
use std::sync::atomic::{AtomicU64, Ordering};

static PROBLEM_PHASES: [(&str, AtomicU64); 5] = [
    ("queue_full", AtomicU64::new(0)),
    ("queue_timeout", AtomicU64::new(0)),
    ("check_timeout", AtomicU64::new(0)),
    ("store_not_ready", AtomicU64::new(0)),
    ("commit_unknown", AtomicU64::new(0)),
];

pub(in crate::runtime_http) fn diagnostics() -> serde_json::Value {
    let phases: serde_json::Map<_, _> = PROBLEM_PHASES.iter()
        .map(|(name, count)| (name.to_string(), json!(count.load(Ordering::Relaxed))))
        .collect();
    json!({
        "problem_phases": phases,
        "publication": super::rest_dispatch::device_space_publication::publication_diagnostics(),
    })
}

#[derive(Debug)]
pub(in crate::runtime_http) struct Problem {
    status: StatusCode,
    bearer_challenge: bool,
    problem_type: Option<&'static str>,
    code: &'static str,
    phase: Option<&'static str>,
    started: std::time::Instant,
    title: &'static str,
    detail: Option<&'static str>,
    extensions: Option<serde_json::Map<String, serde_json::Value>>,
}

pub(in crate::runtime_http) type V1Result<T> = Result<T, Problem>;

impl std::fmt::Display for Problem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.title)
    }
}
impl std::error::Error for Problem {}

impl Problem {
    pub(in crate::runtime_http) fn new(
        status: StatusCode,
        code: &'static str,
        title: &'static str,
    ) -> Self {
        Self {
            status,
            bearer_challenge: false,
            problem_type: None,
            code,
            phase: None,
            started: std::time::Instant::now(),
            title,
            detail: None,
            extensions: None,
        }
    }

    pub(in crate::runtime_http) fn with_extensions(
        status: StatusCode,
        problem_type: &'static str,
        code: &'static str,
        title: &'static str,
        detail: &'static str,
        extensions: serde_json::Map<String, serde_json::Value>,
    ) -> Self {
        Self {
            status,
            bearer_challenge: false,
            problem_type: Some(problem_type),
            code,
            phase: None,
            started: std::time::Instant::now(),
            title,
            detail: Some(detail),
            extensions: Some(extensions),
        }
    }
}

impl Problem {
    pub(in crate::runtime_http) fn with_phase(mut self, phase: &'static str) -> Self {
        self.phase = Some(phase);
        self
    }

    pub(in crate::runtime_http) fn with_phase_since(
        mut self,
        phase: &'static str,
        started: std::time::Instant,
    ) -> Self {
        self.phase = Some(phase);
        self.started = started;
        self
    }

    pub(in crate::runtime_http) fn bearer_challenge(mut self) -> Self {
        self.bearer_challenge = true;
        self
    }

    pub(in crate::runtime_http) fn status(&self) -> StatusCode {
        self.status
    }

    pub(in crate::runtime_http) fn code(&self) -> &'static str {
        self.code
    }
}

impl Problem {
    pub(super) fn body(&self) -> serde_json::Value {
        // Only fixed descriptions enter this transport. Internal paths, identifiers
        // and credential-bearing nested errors are never reflected to callers.
        let mut object = serde_json::Map::new();
        object.insert(
            "type".to_owned(),
            json!(self.problem_type.unwrap_or("about:blank")),
        );
        object.insert("title".to_owned(), json!(self.title));
        object.insert("status".to_owned(), json!(self.status.as_u16()));
        object.insert(
            "detail".to_owned(),
            json!(self.detail.unwrap_or(self.title)),
        );
        object.insert("code".to_owned(), json!(self.code));
        object.insert(
            "retryable".to_owned(),
            json!(self.status == StatusCode::SERVICE_UNAVAILABLE),
        );
        if let Some(phase) = self.phase { object.insert("phase".to_owned(), json!(phase)); }
        if let Some(extensions) = &self.extensions {
            for (key, value) in extensions {
                object.insert(key.clone(), value.clone());
            }
        }
        serde_json::Value::Object(object)
    }
}

impl IntoResponse for Problem {
    fn into_response(self) -> Response {
        if let Some(phase) = self.phase {
            if let Some((_, count)) = PROBLEM_PHASES.iter().find(|(name, _)| *name == phase) {
                count.fetch_add(1, Ordering::Relaxed);
            }
            respire_logging::warn(format_args!("code={} phase={} elapsed_ms={}",
                self.code, phase, self.started.elapsed().as_millis()));
        }
        let mut response = (
            self.status,
            [("content-type", "application/problem+json")],
            Body::from(self.body().to_string()),
        )
            .into_response();
        if self.bearer_challenge {
            response.headers_mut().insert(
                axum::http::header::WWW_AUTHENTICATE,
                axum::http::HeaderValue::from_static("Bearer"),
            );
        }
        response
    }
}
