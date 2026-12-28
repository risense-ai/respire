use serde_json::Value;

#[derive(serde::Serialize)]
pub(super) struct RequestFrame<'a> {
    pub(super) id: u64,
    pub(super) operation: &'a str,
    pub(super) payload: &'a Value,
    pub(super) index_root: Option<std::path::PathBuf>,
    pub(super) transport: bool,
    pub(super) selection: Option<crate::profiles::Selection>,
}

#[derive(serde::Serialize)]
pub(super) struct ResponseFrame<'a> {
    pub(super) id: u64,
    #[serde(flatten)]
    pub(super) body: ResponseBody<'a>,
}

#[derive(serde::Serialize)]
#[serde(untagged)]
pub(super) enum ResponseBody<'a> {
    Result { result: &'a Value },
    Error {
        error: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        metadata_code: Option<&'static str>,
    },
    Callback { callback: &'a Value },
    CallbackResult { callback_result: &'a Value },
    CallbackError { callback_error: String },
}

#[cfg(test)]
#[derive(serde::Serialize)]
pub(super) struct HeartbeatFrame<'a> {
    pub(super) heartbeat: &'a Value,
}
