pub fn status_response(request: &RpcRequest) -> RpcResponse {
    RpcResponse {
        v: PROTOCOL_V,
        id: request.id.clone(),
        operation_id: request.operation_id.clone(),
        scope: request.scope.clone(),
        idempotency_key: request.idempotency_key.clone(),
        ok: true,
        exit: 0,
        bin: bin_version().to_owned(),
        envelope: None,
        error: None,
        code: None,
        web_url: Some(current_url()),
        pid: Some(std::process::id()),
        data_dir: Some(respire_app::service::data_dir().display().to_string()),
    }
}

pub fn error_response(request: &RpcRequest, code: &str, error: &str) -> RpcResponse {
    RpcResponse {
        v: PROTOCOL_V,
        id: request.id.clone(),
        operation_id: request.operation_id.clone(),
        scope: request.scope.clone(),
        idempotency_key: request.idempotency_key.clone(),
        ok: false,
        exit: 1,
        bin: bin_version().to_owned(),
        envelope: None,
        error: Some(error.to_owned()),
        code: Some(code.to_owned()),
        web_url: None,
        pid: Some(std::process::id()),
        data_dir: None,
    }
}

