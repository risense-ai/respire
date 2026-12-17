use axum::{
    body::Body,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde_json::json;

#[derive(Debug)]
pub(in crate::runtime_http) struct Problem {
    status: StatusCode,
    bearer_challenge: bool,
    problem_type: Option<&'static str>,
    code: &'static str,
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
            title,
            detail: Some(detail),
            extensions: Some(extensions),
        }
    }
}

impl Problem {
    pub(in crate::runtime_http) fn bearer_challenge(mut self) -> Self {
        self.bearer_challenge = true;
        self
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
