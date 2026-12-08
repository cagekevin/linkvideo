//! 本机 HTTP 传输：监听、token、8 MB 限长、404 / 401 / 413 / 503、串行。
//!
//! 这里不解析业务 JSON、不算价、不写记录；只把请求收成 `Endpoint + body` 交给 `Handler`。
//! `Service` 在 `app` 层实现 `Handler`，适配器不反向依赖应用层。

use std::io::Read;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::thread::{self, JoinHandle};

use tiny_http::{Header, Method, Request, Response, Server, StatusCode};

pub const DEFAULT_PORT: u16 = 17864;
pub const MAX_BODY: usize = 8 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Endpoint {
    State { include_drafts: bool },
    Drafts,
    Tasks,
}

#[derive(Debug)]
pub struct LocalRequest {
    pub endpoint: Endpoint,
    pub body: Vec<u8>,
}

#[derive(Debug)]
pub struct LocalResponse {
    pub status: u16,
    pub body: String,
}

pub trait Handler: Send + Sync {
    fn handle(&self, request: LocalRequest) -> LocalResponse;
}

pub type HandlerSlot = Arc<OnceLock<Arc<dyn Handler>>>;

/// 持有监听线程；`Drop` 时 unblock 并 join，别让测试或退出流程留下孤儿线程。
pub struct LocalHttp {
    server: Arc<Server>,
    thread: Option<JoinHandle<()>>,
    port: u16,
}

impl LocalHttp {
    pub fn start(
        root: &std::path::Path,
        token: &str,
        ready: Arc<AtomicBool>,
        slot: HandlerSlot,
    ) -> Result<Self, String> {
        Self::start_on(DEFAULT_PORT, root, token, ready, slot)
    }

    pub fn start_on(
        port: u16,
        _root: &std::path::Path,
        token: &str,
        ready: Arc<AtomicBool>,
        slot: HandlerSlot,
    ) -> Result<Self, String> {
        let server = Server::http(format!("127.0.0.1:{port}"))
            .map_err(|error| format!("本机 HTTP 监听失败: {error}"))?;
        let server = Arc::new(server);
        let actual_port = server
            .server_addr()
            .to_ip()
            .map(|address| address.port())
            .unwrap_or(port);

        let worker = Arc::clone(&server);
        let token = token.to_string();
        let thread = thread::spawn(move || {
            loop {
                match worker.recv() {
                    Ok(request) => handle(request, &token, &ready, &slot),
                    Err(_) => break,
                }
            }
        });

        Ok(Self {
            server,
            thread: Some(thread),
            port: actual_port,
        })
    }

    pub fn port(&self) -> u16 {
        self.port
    }
}

impl Drop for LocalHttp {
    fn drop(&mut self) {
        self.server.unblock();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn handle(mut request: Request, token: &str, ready: &AtomicBool, slot: &HandlerSlot) {
    let method = request.method().clone();
    let url = request.url().to_string();
    let path = url.split('?').next().unwrap_or("");

    let endpoint = match (method, path) {
        (Method::Get, "/state") => Some(Endpoint::State {
            include_drafts: include_drafts(&url),
        }),
        (Method::Post, "/drafts") => Some(Endpoint::Drafts),
        (Method::Post, "/tasks") => Some(Endpoint::Tasks),
        _ => None,
    };

    let Some(endpoint) = endpoint else {
        respond(request, 404, json_error("没有这个端点"));
        return;
    };

    // 503 先于鉴权：脚本要能区分「还没扫完」和「token 错」。
    if !ready.load(Ordering::SeqCst) {
        respond(
            request,
            503,
            r#"{"error":"启动中，稍后重试","ready":false}"#.to_string(),
        );
        return;
    }

    if !authorized(&request, token) {
        respond(request, 401, json_error("token 缺失或不对"));
        return;
    }

    let body = match &endpoint {
        Endpoint::State { .. } => Ok(Vec::new()),
        Endpoint::Drafts | Endpoint::Tasks => read_limited(&mut request.as_reader()),
    };
    let body = match body {
        Ok(body) => body,
        Err(status) => {
            respond(
                request,
                status,
                json_error(if status == 413 {
                    "请求体超过 8 MB"
                } else {
                    "读取请求体失败"
                }),
            );
            return;
        }
    };

    let response = match slot.get() {
        Some(handler) => handler.handle(LocalRequest { endpoint, body }),
        None => LocalResponse {
            status: 500,
            body: json_error("服务未就绪"),
        },
    };

    respond(request, response.status, response.body);
}

fn authorized(request: &Request, token: &str) -> bool {
    let expected = format!("Bearer {token}");
    request
        .headers()
        .iter()
        .any(|header| header.field.equiv("Authorization") && header.value.as_str() == expected)
}

fn include_drafts(url: &str) -> bool {
    url.split_once('?')
        .map(|(_, query)| query.split('&').any(|pair| pair == "includeDrafts=1"))
        .unwrap_or(false)
}

fn read_limited(reader: &mut dyn Read) -> Result<Vec<u8>, u16> {
    let mut body = Vec::new();
    let mut limited = reader.take((MAX_BODY + 1) as u64);
    limited.read_to_end(&mut body).map_err(|_| 400u16)?;
    if body.len() > MAX_BODY {
        return Err(413);
    }
    Ok(body)
}

fn respond(request: Request, status: u16, body: String) {
    let header = Header::from_bytes("Content-Type", "application/json").expect("固定头合法");
    let response = Response::from_string(body)
        .with_status_code(StatusCode(status))
        .with_header(header);
    let _ = request.respond(response);
}

fn json_error(message: &str) -> String {
    serde_json::json!({ "error": message }).to_string()
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicBool;

    use super::*;

    struct FixedHandler;

    impl Handler for FixedHandler {
        fn handle(&self, request: LocalRequest) -> LocalResponse {
            LocalResponse {
                status: 200,
                body: format!(
                    "{{\"endpoint\":\"{:?}\",\"len\":{}}}",
                    request.endpoint,
                    request.body.len()
                ),
            }
        }
    }

    fn start(ready: bool, token: &str) -> (LocalHttp, String) {
        let slot: HandlerSlot = Arc::new(OnceLock::new());
        assert!(slot.set(Arc::new(FixedHandler)).is_ok());
        let ready = Arc::new(AtomicBool::new(ready));
        let http = LocalHttp::start_on(0, std::path::Path::new("."), token, ready, slot).unwrap();
        let base = format!("http://127.0.0.1:{}", http.port());
        (http, base)
    }

    fn token() -> &'static str {
        "0123456789abcdef0123456789abcdef"
    }

    #[test]
    fn known_endpoint_without_token_is_401() {
        let (_http, base) = start(true, token());
        let response = reqwest::blocking::Client::new()
            .get(format!("{base}/state"))
            .send()
            .unwrap();
        assert_eq!(response.status().as_u16(), 401);
    }

    #[test]
    fn unknown_path_is_404() {
        let (_http, base) = start(true, token());
        let response = reqwest::blocking::Client::new()
            .get(format!("{base}/nope"))
            .header("Authorization", format!("Bearer {}", token()))
            .send()
            .unwrap();
        assert_eq!(response.status().as_u16(), 404);
    }

    #[test]
    fn not_ready_is_503_before_auth() {
        let (_http, base) = start(false, token());
        let response = reqwest::blocking::Client::new()
            .get(format!("{base}/state"))
            .send()
            .unwrap();
        assert_eq!(response.status().as_u16(), 503);
        assert!(response.text().unwrap().contains("ready"));
    }

    #[test]
    fn ready_false_then_true_switches_503_to_200() {
        let slot: HandlerSlot = Arc::new(OnceLock::new());
        assert!(slot.set(Arc::new(FixedHandler)).is_ok());
        let ready = Arc::new(AtomicBool::new(false));
        let http = LocalHttp::start_on(
            0,
            std::path::Path::new("."),
            token(),
            Arc::clone(&ready),
            slot,
        )
        .unwrap();
        let base = format!("http://127.0.0.1:{}", http.port());
        let client = reqwest::blocking::Client::new();

        assert_eq!(
            client
                .get(format!("{base}/state"))
                .send()
                .unwrap()
                .status()
                .as_u16(),
            503
        );

        ready.store(true, Ordering::SeqCst);
        assert_eq!(
            client
                .get(format!("{base}/state"))
                .header("Authorization", format!("Bearer {}", token()))
                .send()
                .unwrap()
                .status()
                .as_u16(),
            200
        );
    }

    #[test]
    fn state_carries_include_drafts_and_post_body() {
        let (_http, base) = start(true, token());
        let client = reqwest::blocking::Client::new();

        let response = client
            .get(format!("{base}/state?includeDrafts=1"))
            .header("Authorization", format!("Bearer {}", token()))
            .send()
            .unwrap();
        assert_eq!(response.status().as_u16(), 200);
        assert!(response.text().unwrap().contains("include_drafts: true"));

        let response = client
            .post(format!("{base}/drafts"))
            .header("Authorization", format!("Bearer {}", token()))
            .body("{\"tasks\":[]}")
            .send()
            .unwrap();
        assert_eq!(response.status().as_u16(), 200);
        assert!(response.text().unwrap().contains("\"len\":12"));
    }

    #[test]
    fn occupied_port_fails_without_blocking_caller() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let slot: HandlerSlot = Arc::new(OnceLock::new());
        let result = LocalHttp::start_on(
            port,
            std::path::Path::new("."),
            token(),
            Arc::new(AtomicBool::new(true)),
            slot,
        );
        assert!(result.is_err());
    }

    #[test]
    fn restart_with_new_token_rejects_old_token() {
        let (first_http, first_base) = start(true, token());
        let client = reqwest::blocking::Client::new();
        assert_eq!(
            client
                .get(format!("{first_base}/state"))
                .header("Authorization", format!("Bearer {}", token()))
                .send()
                .unwrap()
                .status()
                .as_u16(),
            200
        );
        drop(first_http);

        let (_second_http, second_base) = start(true, "fedcba9876543210fedcba9876543210");
        assert_eq!(
            client
                .get(format!("{second_base}/state"))
                .header("Authorization", format!("Bearer {}", token()))
                .send()
                .unwrap()
                .status()
                .as_u16(),
            401
        );
        assert_eq!(
            client
                .get(format!("{second_base}/state"))
                .header("Authorization", "Bearer fedcba9876543210fedcba9876543210")
                .send()
                .unwrap()
                .status()
                .as_u16(),
            200
        );
    }

    #[test]
    fn body_over_8mb_is_413() {
        let (_http, base) = start(true, token());
        let body = vec![b'x'; MAX_BODY + 1];
        let response = reqwest::blocking::Client::new()
            .post(format!("{base}/tasks"))
            .header("Authorization", format!("Bearer {}", token()))
            .body(body)
            .send()
            .unwrap();
        assert_eq!(response.status().as_u16(), 413);
    }
}
