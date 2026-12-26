//! D-908：本机 / 局域网大模型 OpenAI 兼容接口的 HTTP 传输。
//!
//! 联网能力只放在 `core/fetch`（与官网补参同一网络边界）；`core/ingest` 仅通过
//! `local_llm::LlmHttpClient` 注入调用，自身不依赖 HTTP 客户端（R-15）。
//! 不读取云端凭据、不使用系统代理（避免 127.0.0.1 被代理绕出），只访问用户配置的地址。

use std::time::Duration;

pub struct HttpResponse {
    pub status: u16,
    pub body: String,
}

fn agent(timeout: Duration) -> ureq::Agent {
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
        .http_status_as_error(false)
        .proxy(None)
        .build();
    config.into()
}

pub fn get(url: &str, headers: &[(&str, &str)], timeout: Duration) -> Result<HttpResponse, String> {
    let agent = agent(timeout);
    let mut req = agent.get(url);
    for (k, v) in headers {
        req = req.header(*k, *v);
    }
    let mut resp = req.call().map_err(|e| e.to_string())?;
    let status = resp.status().as_u16();
    let body = resp.body_mut().read_to_string().map_err(|e| e.to_string())?;
    Ok(HttpResponse { status, body })
}

pub fn post_json(
    url: &str,
    headers: &[(&str, &str)],
    body: &str,
    timeout: Duration,
) -> Result<HttpResponse, String> {
    let agent = agent(timeout);
    let mut req = agent.post(url);
    for (k, v) in headers {
        req = req.header(*k, *v);
    }
    let mut resp = req.send(body.to_string()).map_err(|e| e.to_string())?;
    let status = resp.status().as_u16();
    let text = resp.body_mut().read_to_string().map_err(|e| e.to_string())?;
    Ok(HttpResponse { status, body: text })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;

    #[test]
    fn get_and_post_reach_local_server_and_keep_status() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind local");
        let port = listener.local_addr().unwrap().port();
        let handle = thread::spawn(move || {
            for _ in 0..3 {
                let (mut sock, _) = listener.accept().expect("accept");
                let mut buf = [0u8; 4096];
                let n = sock.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let (status, body) = if req.starts_with("GET /v1/models") {
                    ("200 OK", r#"{"data":[{"id":"m1"}]}"#)
                } else if req.starts_with("POST /v1/chat/completions") {
                    ("200 OK", r#"{"choices":[{"message":{"content":"ok"}}]}"#)
                } else {
                    ("404 Not Found", "not found")
                };
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = sock.write_all(resp.as_bytes());
            }
        });
        let base = format!("http://127.0.0.1:{port}/v1");
        let r = get(&format!("{base}/models"), &[], Duration::from_secs(5)).expect("GET");
        assert_eq!(r.status, 200);
        assert!(r.body.contains("m1"));
        let p = post_json(
            &format!("{base}/chat/completions"),
            &[("Content-Type", "application/json")],
            r#"{"model":"m1"}"#,
            Duration::from_secs(5),
        )
        .expect("POST");
        assert_eq!(p.status, 200);
        assert!(p.body.contains("ok"));
        let nf = get(&format!("{base}/missing"), &[], Duration::from_secs(5)).expect("404 not Err");
        assert_eq!(nf.status, 404);
        handle.join().ok();
    }
}
