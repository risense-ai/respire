#![cfg(test)]

use super::*;
use anyhow::{ensure, Context};
use flate2::read::GzDecoder;
use respire_app::transport::remote::RemoteConfig;
use std::io::Read;
use std::time::Duration;
use tiny_http::{Request, Response, Server};

pub type Step = (&'static str, u16, Value);

pub fn ok(route: &'static str, reply: Value) -> Step {
    (route, 200, reply)
}

pub fn decode(bytes: &[u8], encoding: &str) -> Result<Value> {
    let mut data = Vec::new();
    match encoding {
        "gzip" => {
            GzDecoder::new(bytes).read_to_end(&mut data)?;
        }
        "identity" => data.extend_from_slice(bytes),
        _ => anyhow::bail!("unexpected request encoding"),
    }
    ensure!(clean(std::str::from_utf8(&data)?), "raw body disclosure");
    let value: Value = serde_json::from_slice(&data)?;
    ensure!(clean(&value.to_string()), "decoded body disclosure");
    Ok(value)
}

fn inspect(req: &mut Request, path: &str) -> Result<Value> {
    ensure!(clean(req.url()), "request target disclosure");
    ensure!(req.url() == path, "unexpected request target for {path}");
    let mut auth = 0;
    let mut encoding = "identity".to_owned();
    for header in req.headers() {
        if header.field.equiv("Authorization") {
            ensure!(
                header.value.as_str() == format!("Bearer {AUTH}"),
                "unexpected credentials"
            );
            auth += 1;
        } else {
            ensure!(
                [
                    "Host",
                    "User-Agent",
                    "Accept",
                    "Accept-Encoding",
                    "Connection",
                    "Content-Type",
                    "Content-Encoding",
                    "Content-Length",
                    "Transfer-Encoding"
                ]
                .iter()
                .any(|name| header.field.equiv(name)),
                "unexpected header"
            );
            ensure!(clean(&header.to_string()), "header disclosure");
            if header.field.equiv("Content-Encoding") {
                encoding = header.value.as_str().to_owned();
            }
        }
    }
    ensure!(auth == 1, "missing or repeated credentials");
    let mut bytes = vec![];
    req.as_reader().read_to_end(&mut bytes)?;
    if matches!(
        path,
        "/push" | "/push/batch" | "/v2/push/batch" | "/forget" | "/v2/conflicts/resolve"
    ) {
        ensure!(req.method().as_str() == "POST");
        decode(&bytes, &encoding)
    } else {
        ensure!(req.method().as_str() == "GET" && bytes.is_empty());
        Ok(Value::Null)
    }
}

// Capture outside the adapter, including failed requests. A truncated response
// loses the receipt after the peer has consumed the complete operation.
pub fn capture<T>(
    steps: Vec<Step>,
    run: impl FnOnce(&RemoteTransport) -> Result<T>,
) -> Result<(Result<T>, Vec<Value>)> {
    let server = Server::http("127.0.0.1:0").map_err(|e| anyhow::anyhow!("{e}"))?;
    let remote = RemoteTransport::new(RemoteConfig {
        address: format!("http://{}", server.server_addr()),
        token: AUTH.into(),
    });
    std::thread::scope(|scope| {
        let (done, signal) = std::sync::mpsc::channel::<()>();
        let worker = scope.spawn(move || -> Result<Vec<Value>> {
            let mut posts = Vec::new();
            for (path, status, reply) in steps {
                let mut request = server.recv_timeout(Duration::from_secs(5))?
                    .with_context(|| format!("missing {path}"))?;
                let body = inspect(&mut request, path)?;
                if request.method().as_str() == "POST" {
                    posts.push(body);
                }
                if status == 0 {
                    request.respond(Response::from_string("{"))?;
                    continue;
                }
                let response = match (path, status, reply) {
                    ("/v2/push/batch", 200, Value::Null) => {
                        let operation = &posts.last().unwrap()["items"][0];
                        json!({"results":[{
                            "op_id":operation["op_id"], "status":"applied",
                            "stored_rev":2, "head_rev":2
                        }]})
                    }
                    ("/v2/pull?epoch=e&after=0", 200, Value::Null) => {
                        let operation = &posts[0]["items"][0];
                        json!({
                            "epoch":"e", "cursor":2, "until":2, "has_more":false, "total":1, "alive":1,
                            "changes":[{"rev":2, "status":"applied", "blob":operation["blob"], "op_id":operation["op_id"]}]
                        })
                    }
                    (_, _, reply) => reply,
                };
                request.respond(Response::from_string(response.to_string()).with_status_code(status))?;
            }
            // Keep the listener alive until sync returns, including for zero-send tests.
            while matches!(signal.try_recv(), Err(std::sync::mpsc::TryRecvError::Empty)) {
                ensure!(server.recv_timeout(Duration::from_millis(10))?.is_none(), "unexpected additional request");
            }
            Ok(posts)
        });
        let result = run(&remote);
        drop(done);
        if let Err(err) = &result {
            println!("client error: {err:#} {err:#?}");
        }
        let requests = worker.join().unwrap()?;
        Ok((result, requests))
    })
}

pub fn blob(body: &Value, v2: bool, stamp: &str) -> Result<()> {
    ensure!(body["ciphertext"]
        .as_str()
        .is_some_and(|s| s.starts_with("rsrs:v1:")));
    check_blob(body, v2, stamp, false, payload())
}

pub fn check_blob(
    body: &Value,
    v2: bool,
    stamp: &str,
    deleted: bool,
    mut wanted: Value,
) -> Result<()> {
    let mut expected = json!({"id":"entry","ciphertext":body["ciphertext"],"nonce":body["nonce"],"embedding_enc":"","updated_at":stamp,"deleted":deleted});
    if v2 {
        expected["user"] = json!("routing");
    }
    ensure!(
        body == &expected,
        "unexpected blob fields or routing controls"
    );
    let cipher = body["ciphertext"].as_str().context("ciphertext")?;
    let nonce = body["nonce"].as_str().context("nonce")?;
    ensure!(hex::decode(nonce)?.len() == 12);

    let plaintext = keys()?.decrypt_content(cipher, nonce)?;

    if stamp != TIME && !deleted {
        wanted["updated_at"] = json!(stamp);
    }
    ensure!(
        serde_json::from_str::<Value>(&plaintext)? == wanted,
        "authenticated payload differs"
    );
    Ok(())
}

pub fn batch(body: &Value, v2: bool, stamp: &str) -> Result<()> {
    let item = &body["items"][0];
    if v2 {
        let op = item["op_id"].as_str().context("operation identity")?;
        ensure!(hex::decode(op)?.len() == 16);
        ensure!(
            *body
                == json!({"epoch":"e","items":[{"op_id":op,"base_rev":null,"parent_op_id":null,"blob":item["blob"]}]}),
            "V2 wrapper"
        );
        blob(&item["blob"], true, stamp)
    } else {
        ensure!(*body == json!({"items":[item]}), "V1 wrapper");
        blob(item, false, stamp)
    }
}
