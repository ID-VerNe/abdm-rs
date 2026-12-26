//! Integration tests for `abdm-bridge`:
//! - Every HTTP endpoint (`/add`, `/queues`, `/ping`, `/start-headless-download`)
//! - No API-key authentication on the local loopback bridge
//! - Request-ID deduplication across retries
//! - CORS headers and `OPTIONS` preflight
//! - Invalid JSON handling, concurrent requests, graceful shutdown
//! - End-to-end Native Messaging stdio pipe -> live axum HTTP server -> backend -> framed reply

use abdm_bridge::native_messaging::{
    generate_id, MessageContent, NativeMessagingHost, NativeMessagingMessage,
    NativeMessagingRouter, TypeSafeStdioProtocol,
};
use abdm_bridge::{
    AddDownloadOptionsFromIntegration, AddDownloadsFromIntegration, ApiQueueModel, BridgeClient,
    BridgeError, DownloadCredentialsFromIntegration, HttpBackendAdapter,
    HttpDownloadCredentialsFromIntegration, IntegrationBackend, IntegrationServer,
    IntegrationSettings, NewDownloadTask, API_KEY_HEADER,
};
use async_trait::async_trait;
use std::collections::BTreeMap;
use std::io::Cursor;
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct RecordingBackend {
    ui_adds: Mutex<Vec<AddDownloadsFromIntegration>>,
    headless_adds: Mutex<Vec<NewDownloadTask>>,
    queues: Mutex<Vec<ApiQueueModel>>,
    pings: Mutex<usize>,
}

impl RecordingBackend {
    fn with_queues(queues: Vec<ApiQueueModel>) -> Self {
        Self {
            queues: Mutex::new(queues),
            ..Self::default()
        }
    }
}

#[async_trait]
impl IntegrationBackend for RecordingBackend {
    async fn add_download_ui(
        &self,
        request: AddDownloadsFromIntegration,
    ) -> abdm_bridge::Result<()> {
        self.ui_adds.lock().unwrap().push(request);
        Ok(())
    }

    async fn add_download_headless(&self, task: NewDownloadTask) -> abdm_bridge::Result<i64> {
        let mut guard = self.headless_adds.lock().unwrap();
        guard.push(task);
        Ok(guard.len() as i64)
    }

    async fn list_queues(&self) -> abdm_bridge::Result<Vec<ApiQueueModel>> {
        Ok(self.queues.lock().unwrap().clone())
    }

    async fn ping(&self) -> abdm_bridge::Result<()> {
        *self.pings.lock().unwrap() += 1;
        Ok(())
    }
}

#[tokio::test]
async fn http_endpoints_and_status_codes_and_content_types() {
    let backend = Arc::new(RecordingBackend::with_queues(vec![
        ApiQueueModel {
            id: 1,
            name: "Main".into(),
        },
        ApiQueueModel {
            id: 2,
            name: "Night".into(),
        },
    ]));
    let settings = IntegrationSettings::new(0);
    let handle = IntegrationServer::new(backend.clone(), settings)
        .start()
        .await
        .unwrap();
    let base = format!("http://127.0.0.1:{}", handle.port());
    let http = reqwest::Client::builder().no_proxy().build().unwrap();

    // POST /ping
    let resp = http.post(format!("{base}/ping")).send().await.unwrap();
    assert_eq!(resp.status(), 200);
    assert!(resp
        .headers()
        .get("content-type")
        .unwrap()
        .to_str()
        .unwrap()
        .starts_with("text/plain"));
    assert_eq!(resp.text().await.unwrap(), "pong");
    assert_eq!(*backend.pings.lock().unwrap(), 1);

    // GET /queues
    let resp = http.get(format!("{base}/queues")).send().await.unwrap();
    assert_eq!(resp.status(), 200);
    assert!(resp
        .headers()
        .get("content-type")
        .unwrap()
        .to_str()
        .unwrap()
        .starts_with("application/json"));
    let queues: Vec<ApiQueueModel> = resp.json().await.unwrap();
    assert_eq!(queues.len(), 2);
    assert_eq!(queues[0].name, "Main");

    // POST /add with valid payload + headers + requestId
    let mut hdrs = BTreeMap::new();
    hdrs.insert("Referer".into(), "https://example.com/page".into());
    let add_req = AddDownloadsFromIntegration {
        items: vec![DownloadCredentialsFromIntegration::Http(
            HttpDownloadCredentialsFromIntegration {
                link: "https://example.com/file.zip".into(),
                headers: Some(hdrs),
                download_page: Some("https://example.com/page".into()),
                suggested_name: Some("文件.zip".into()),
            },
        )],
        options: AddDownloadOptionsFromIntegration {
            silent_add: false,
            silent_start: false,
        },
        request_id: Some("dup-1".into()),
    };
    let resp = http
        .post(format!("{base}/add"))
        .json(&add_req)
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    assert!(resp
        .headers()
        .get("content-type")
        .unwrap()
        .to_str()
        .unwrap()
        .starts_with("text/plain"));
    assert_eq!(resp.text().await.unwrap(), "OK");

    // Duplicate requestId should return 200 OK without calling backend again
    let resp = http
        .post(format!("{base}/add"))
        .json(&add_req)
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    assert_eq!(backend.ui_adds.lock().unwrap().len(), 1);

    // Invalid JSON -> 400
    let resp = http
        .post(format!("{base}/add"))
        .header("content-type", "application/json")
        .body("{not valid json")
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 400);

    // POST /start-headless-download works without any API key.
    let task = NewDownloadTask {
        download_source: DownloadCredentialsFromIntegration::http("https://example.com/h.bin"),
        folder: Some(r"C:\Downloads".into()),
        name: Some("h.bin".into()),
        queue_id: Some(1),
        category_id: None,
        start_download: true,
        start_queue: false,
    };
    let resp = http
        .post(format!("{base}/start-headless-download"))
        .json(&task)
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    assert_eq!(resp.text().await.unwrap(), "OK");
    assert_eq!(backend.headless_adds.lock().unwrap().len(), 1);

    // A legacy X-Api-Key header from older extensions is accepted and ignored.
    let resp = http
        .post(format!("{base}/ping"))
        .header(API_KEY_HEADER, "legacy-key")
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    assert_eq!(resp.text().await.unwrap(), "pong");

    // CORS preflight OPTIONS /add
    let resp = http
        .request(reqwest::Method::OPTIONS, format!("{base}/add"))
        .header(
            "origin",
            "chrome-extension://bbobopahenonfdgjgaleledndnnfhooj",
        )
        .header("access-control-request-method", "POST")
        .header("access-control-request-headers", "content-type,x-api-key")
        .send()
        .await
        .unwrap();
    assert!(resp.status().is_success());
    assert!(resp.headers().contains_key("access-control-allow-origin"));

    // Graceful shutdown
    handle.shutdown().await.unwrap();
    let after = http.post(format!("{base}/ping")).send().await;
    assert!(after.is_err());
}

#[tokio::test]
async fn local_bridge_never_requires_authentication() {
    let backend = Arc::new(RecordingBackend::default());
    let handle = IntegrationServer::new(backend, IntegrationSettings::new(0))
        .start()
        .await
        .unwrap();
    let port = handle.port();
    let client = BridgeClient::new(port).unwrap();

    assert!(client.check_server().await);
    client.ping().await.unwrap();
    assert!(client.list_queues().await.unwrap().is_empty());

    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    let add = AddDownloadsFromIntegration {
        items: vec![DownloadCredentialsFromIntegration::http(
            "https://example.com/no-key.bin",
        )],
        options: AddDownloadOptionsFromIntegration::default(),
        request_id: None,
    };
    let resp = http
        .post(format!("http://127.0.0.1:{port}/add"))
        .json(&add)
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);

    let task = NewDownloadTask {
        download_source: DownloadCredentialsFromIntegration::http("https://example.com/h2.bin"),
        folder: None,
        name: None,
        queue_id: None,
        category_id: None,
        start_download: true,
        start_queue: false,
    };
    client.start_headless_download(&task).await.unwrap();

    handle.shutdown().await.unwrap();
}

#[tokio::test]
async fn concurrent_requests_succeed() {
    let backend = Arc::new(RecordingBackend::default());
    let handle = IntegrationServer::new(backend.clone(), IntegrationSettings::new(0))
        .start()
        .await
        .unwrap();
    let client = BridgeClient::new(handle.port()).unwrap();

    let mut tasks = Vec::new();
    for i in 0..16 {
        let c = client.clone();
        tasks.push(tokio::spawn(async move {
            let req = AddDownloadsFromIntegration {
                items: vec![DownloadCredentialsFromIntegration::http(format!(
                    "https://example.com/item-{i}.bin"
                ))],
                options: AddDownloadOptionsFromIntegration::default(),
                request_id: Some(format!("req-{i}")),
            };
            c.send_add(&req).await.unwrap();
        }));
    }
    for t in tasks {
        t.await.unwrap();
    }

    assert_eq!(backend.ui_adds.lock().unwrap().len(), 16);
    handle.shutdown().await.unwrap();
}

#[tokio::test]
async fn router_handles_all_defined_actions_and_errors() {
    let backend = Arc::new(RecordingBackend::default());
    let router = NativeMessagingRouter::with_default_handlers(backend.clone());

    // ping
    let ping_req = NativeMessagingMessage {
        id: "B_1".into(),
        content: MessageContent {
            action: Some("ping".into()),
            is_error: false,
            payload: "null".into(),
        },
    };
    let ping_resp = router.handle(&ping_req).await.unwrap();
    assert_eq!(ping_resp.id, "B_1");
    assert!(!ping_resp.content.is_error);
    assert_eq!(ping_resp.content.payload, "true");

    // add
    let payload = serde_json::to_string(&AddDownloadsFromIntegration {
        items: vec![DownloadCredentialsFromIntegration::http(
            "https://example.com/a.zip",
        )],
        options: AddDownloadOptionsFromIntegration {
            silent_add: true,
            silent_start: false,
        },
        request_id: Some("nm-1".into()),
    })
    .unwrap();
    let add_req = NativeMessagingMessage {
        id: "B_2".into(),
        content: MessageContent {
            action: Some("add".into()),
            is_error: false,
            payload,
        },
    };
    let add_resp = router.handle(&add_req).await.unwrap();
    assert_eq!(add_resp.id, "B_2");
    assert!(!add_resp.content.is_error);
    assert_eq!(add_resp.content.payload, "true");
    assert_eq!(backend.ui_adds.lock().unwrap().len(), 1);

    // bad add payload -> is_error = true envelope preserving request id
    let bad_req = NativeMessagingMessage {
        id: "B_3".into(),
        content: MessageContent {
            action: Some("add".into()),
            is_error: false,
            payload: "not-json".into(),
        },
    };
    let bad_resp = router.handle(&bad_req).await.unwrap();
    assert_eq!(bad_resp.id, "B_3");
    assert!(bad_resp.content.is_error);

    // unknown action -> HandlerNotFound
    let unknown_req = NativeMessagingMessage {
        id: "B_4".into(),
        content: MessageContent {
            action: Some("does_not_exist".into()),
            is_error: false,
            payload: "null".into(),
        },
    };
    assert!(matches!(
        router.handle(&unknown_req).await,
        Err(abdm_bridge::BridgeError::HandlerNotFound(_))
    ));
}

#[tokio::test]
async fn end_to_end_native_messaging_forwards_to_live_http_bridge() {
    // 1. Start live axum HTTP bridge backed by RecordingBackend
    let backend = Arc::new(RecordingBackend::default());
    let server = IntegrationServer::new(backend.clone(), IntegrationSettings::new(0))
        .start()
        .await
        .unwrap();

    // 2. Wire Native Messaging host through HttpBackendAdapter -> BridgeClient -> live HTTP server
    let client = BridgeClient::new(server.port()).unwrap();
    let adapter = Arc::new(HttpBackendAdapter::new(client));
    let host = NativeMessagingHost::with_backend(adapter);

    // 3. Encode ping + add (with CJK suggestedName) + unknown action into a binary stdio stream
    let mut input_bytes = Vec::new();
    {
        let mut writer =
            TypeSafeStdioProtocol::new(Cursor::new(Vec::<u8>::new()), &mut input_bytes);
        writer
            .send(&NativeMessagingMessage {
                id: "B_ping".into(),
                content: MessageContent {
                    action: Some("ping".into()),
                    is_error: false,
                    payload: "null".into(),
                },
            })
            .unwrap();

        let add_payload = serde_json::to_string(&AddDownloadsFromIntegration {
            items: vec![DownloadCredentialsFromIntegration::Http(
                HttpDownloadCredentialsFromIntegration {
                    link: "https://cdn.example.com/archive.tar.gz".into(),
                    headers: Some(BTreeMap::from([("Cookie".into(), "sid=xyz".into())])),
                    download_page: Some("https://cdn.example.com/index.html".into()),
                    suggested_name: Some("测试压缩包.tar.gz".into()),
                },
            )],
            options: AddDownloadOptionsFromIntegration {
                silent_add: false,
                silent_start: true,
            },
            request_id: Some("e2e-req-1".into()),
        })
        .unwrap();

        writer
            .send(&NativeMessagingMessage {
                id: "B_add".into(),
                content: MessageContent {
                    action: Some("add".into()),
                    is_error: false,
                    payload: add_payload,
                },
            })
            .unwrap();

        writer
            .send(&NativeMessagingMessage {
                id: generate_id(),
                content: MessageContent {
                    action: Some("unknown".into()),
                    is_error: false,
                    payload: "null".into(),
                },
            })
            .unwrap();
    }

    // 4. Run host loop over in-memory pipes
    let mut output_bytes = Vec::new();
    let stats = host
        .run_streams(Cursor::new(input_bytes), &mut output_bytes)
        .await
        .unwrap();
    assert_eq!(stats.messages_handled, 2);
    assert_eq!(stats.errors_replied, 1);

    // 5. Decode framed responses
    let mut reader = TypeSafeStdioProtocol::new(Cursor::new(output_bytes), Vec::new());
    let r1 = reader.receive().unwrap().unwrap();
    assert_eq!(r1.id, "B_ping");
    assert!(!r1.content.is_error);
    assert_eq!(r1.content.payload, "true");

    let r2 = reader.receive().unwrap().unwrap();
    assert_eq!(r2.id, "B_add");
    assert!(!r2.content.is_error);
    assert_eq!(r2.content.payload, "true");

    let r3 = reader.receive().unwrap().unwrap();
    assert!(r3.content.is_error);
    assert!(r3.content.payload.contains("unknown"));

    assert!(reader.receive().unwrap().is_none());

    // 6. Verify RecordingBackend behind HTTP bridge received exact download credentials
    {
        let recorded = backend.ui_adds.lock().unwrap();
        assert_eq!(recorded.len(), 1);
        assert_eq!(recorded[0].request_id.as_deref(), Some("e2e-req-1"));
        assert!(recorded[0].options.silent_start);
        let item = &recorded[0].items[0];
        assert_eq!(item.link(), "https://cdn.example.com/archive.tar.gz");
        assert_eq!(item.suggested_name(), Some("测试压缩包.tar.gz"));
        assert_eq!(
            item.download_page(),
            Some("https://cdn.example.com/index.html")
        );
        assert_eq!(
            item.headers().unwrap().get("Cookie").map(String::as_str),
            Some("sid=xyz")
        );
    }

    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn rejects_non_json_content_type_on_mutating_endpoints() {
    let backend = Arc::new(RecordingBackend::default());
    let handle = IntegrationServer::new(backend.clone(), IntegrationSettings::new(0))
        .start()
        .await
        .unwrap();
    let base = format!("http://127.0.0.1:{}", handle.port());
    let http = reqwest::Client::builder().no_proxy().build().unwrap();

    let add_body = r#"{"items":[{"type":"http","link":"https://example.com/a.bin"}]}"#;
    let resp = http
        .post(format!("{base}/add"))
        .header("content-type", "text/plain")
        .body(add_body)
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 415);

    let resp = http
        .post(format!("{base}/add"))
        .body(add_body)
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 415);

    let headless_body = r#"{"downloadSource":{"type":"http","link":"https://example.com/b.bin"}}"#;
    let resp = http
        .post(format!("{base}/start-headless-download"))
        .header("content-type", "text/plain")
        .body(headless_body)
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 415);

    assert!(backend.ui_adds.lock().unwrap().is_empty());
    assert!(backend.headless_adds.lock().unwrap().is_empty());

    handle.shutdown().await.unwrap();
}

#[tokio::test]
async fn cors_allows_extensions_and_loopback_and_rejects_third_party_origins() {
    let backend = Arc::new(RecordingBackend::default());
    let handle = IntegrationServer::new(backend, IntegrationSettings::new(0))
        .start()
        .await
        .unwrap();
    let base = format!("http://127.0.0.1:{}", handle.port());
    let http = reqwest::Client::builder().no_proxy().build().unwrap();

    // Disallowed third-party origins are rejected with 403 and receive no ACAO header.
    for origin in [
        "https://evil.example.com",
        "http://127.0.0.1.evil.com",
        "http://localhost.evil.com:8080",
    ] {
        let resp = http
            .get(format!("{base}/queues"))
            .header("origin", origin)
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 403);
        assert!(
            !resp.headers().contains_key("access-control-allow-origin"),
            "unexpected ACAO header for disallowed origin {origin}"
        );
    }

    // Extension and loopback origins are allowed.
    for origin in [
        "chrome-extension://bbobopahenonfdgjgaleledndnnfhooj",
        "moz-extension://12345678-1234-1234-1234-1234567890ab",
        "safari-web-extension://abcdef",
        "extension://some-id",
        "http://127.0.0.1",
        "http://127.0.0.1:15151",
        "http://localhost:3000",
    ] {
        let resp = http
            .get(format!("{base}/queues"))
            .header("origin", origin)
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 200);
        assert_eq!(
            resp.headers()
                .get("access-control-allow-origin")
                .and_then(|v| v.to_str().ok()),
            Some(origin),
            "expected ACAO echo for allowed origin {origin}"
        );
    }

    handle.shutdown().await.unwrap();
}

async fn send_raw_http(port: u16, raw_request: &str) -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .unwrap();
    stream.write_all(raw_request.as_bytes()).await.unwrap();
    stream.flush().await.unwrap();
    let mut buf = Vec::new();
    stream.read_to_end(&mut buf).await.unwrap();
    String::from_utf8_lossy(&buf).into_owned()
}

#[tokio::test]
async fn rejects_non_loopback_missing_duplicate_and_wrong_port_host_headers() {
    let backend = Arc::new(RecordingBackend::default());
    let handle = IntegrationServer::new(backend.clone(), IntegrationSettings::new(0))
        .start()
        .await
        .unwrap();
    let port = handle.port();
    let wrong_port = if port == 65535 { port - 1 } else { port + 1 };

    let headless_body = r#"{"downloadSource":{"type":"http","link":"http://127.0.0.1:1/inert-probe","headers":{"X-Probe":"1"}},"name":"probe.txt","startDownload":true}"#;
    let add_body = r#"{"items":[{"type":"http","link":"http://127.0.0.1:1/inert-probe"}]}"#;

    // 1. DNS rebinding Host across all four bridge endpoints -> 403 Forbidden, zero backend calls.
    for raw in [
        format!(
            "POST /start-headless-download HTTP/1.1\r\nHost: rebind.example:{port}\r\nOrigin: http://rebind.example:{port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{headless_body}",
            headless_body.len()
        ),
        format!(
            "POST /add HTTP/1.1\r\nHost: rebind.example:{port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{add_body}",
            add_body.len()
        ),
        format!("GET /queues HTTP/1.1\r\nHost: rebind.example:{port}\r\nConnection: close\r\n\r\n"),
        format!("POST /ping HTTP/1.1\r\nHost: rebind.example:{port}\r\nConnection: close\r\n\r\n"),
    ] {
        let resp = send_raw_http(port, &raw).await;
        assert!(
            resp.starts_with("HTTP/1.1 403"),
            "expected 403 for rebind Host, got: {resp}"
        );
    }

    // 2. Missing Host header (HTTP/1.0) -> 403 Forbidden.
    let resp = send_raw_http(port, "GET /queues HTTP/1.0\r\nConnection: close\r\n\r\n").await;
    assert!(
        resp.starts_with("HTTP/1.0 403") || resp.starts_with("HTTP/1.1 403"),
        "expected 403 for missing Host, got: {resp}"
    );

    // 3. Duplicate Host headers -> rejected (403 from middleware or 400 from HTTP parser).
    let dup_req = format!(
        "GET /queues HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
    );
    let resp = send_raw_http(port, &dup_req).await;
    assert!(
        resp.starts_with("HTTP/1.1 403") || resp.starts_with("HTTP/1.1 400"),
        "expected 403/400 for duplicate Host, got: {resp}"
    );

    // 4. Wrong-port Host and omitted port (when bound != 80) -> 403 Forbidden.
    for bad_host in [
        format!("127.0.0.1:{wrong_port}"),
        "127.0.0.1".to_string(),
        format!("localhost:{wrong_port}"),
        format!("[::1]:{wrong_port}"),
    ] {
        let req = format!("GET /queues HTTP/1.1\r\nHost: {bad_host}\r\nConnection: close\r\n\r\n");
        let resp = send_raw_http(port, &req).await;
        assert!(
            resp.starts_with("HTTP/1.1 403"),
            "expected 403 for Host {bad_host}, got: {resp}"
        );
    }

    // 5. Valid Host with disallowed Origin on mutating endpoint -> 403 Forbidden.
    let bad_origin_req = format!(
        "POST /start-headless-download HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: https://evil.example.com\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{headless_body}",
        headless_body.len()
    );
    let resp = send_raw_http(port, &bad_origin_req).await;
    assert!(
        resp.starts_with("HTTP/1.1 403"),
        "expected 403 for disallowed Origin, got: {resp}"
    );

    // Confirm zero backend invocations across all rejected requests.
    assert!(backend.ui_adds.lock().unwrap().is_empty());
    assert!(backend.headless_adds.lock().unwrap().is_empty());
    assert_eq!(*backend.pings.lock().unwrap(), 0);

    // 6. Valid loopback Hosts (127.0.0.1, localhost, [::1]) with allowed extension Origin -> 200 OK.
    for valid_host in [
        format!("127.0.0.1:{port}"),
        format!("localhost:{port}"),
        format!("[::1]:{port}"),
    ] {
        let req = format!(
            "POST /ping HTTP/1.1\r\nHost: {valid_host}\r\nOrigin: chrome-extension://bbobopahenonfdgjgaleledndnnfhooj\r\nConnection: close\r\n\r\n"
        );
        let resp = send_raw_http(port, &req).await;
        assert!(
            resp.starts_with("HTTP/1.1 200"),
            "expected 200 for valid Host {valid_host}, got: {resp}"
        );
    }
    assert_eq!(*backend.pings.lock().unwrap(), 3);

    handle.shutdown().await.unwrap();
}

#[tokio::test]
async fn api_token_enforced_when_configured() {
    let backend = Arc::new(RecordingBackend::default());
    let settings = IntegrationSettings::new(0).with_api_token("secret-token-42");
    let handle = IntegrationServer::new(backend, settings)
        .start()
        .await
        .unwrap();
    let base = format!("http://127.0.0.1:{}", handle.port());
    let http = reqwest::Client::builder().no_proxy().build().unwrap();

    // Missing token -> 401
    let resp = http.get(format!("{base}/queues")).send().await.unwrap();
    assert_eq!(resp.status(), 401);
    let resp = http.post(format!("{base}/ping")).send().await.unwrap();
    assert_eq!(resp.status(), 401);

    // Wrong token -> 401
    let resp = http
        .post(format!("{base}/ping"))
        .header(API_KEY_HEADER, "wrong-token")
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 401);

    // Valid X-Api-Key -> 200
    let resp = http
        .post(format!("{base}/ping"))
        .header(API_KEY_HEADER, "secret-token-42")
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);

    // Valid Authorization: Bearer -> 200
    let resp = http
        .get(format!("{base}/queues"))
        .header("authorization", "Bearer secret-token-42")
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);

    // Valid token + valid JSON on /add -> 200
    let resp = http
        .post(format!("{base}/add"))
        .header("authorization", "Bearer secret-token-42")
        .header("content-type", "application/json")
        .body(r#"{"items":[{"type":"http","link":"https://example.com/ok.bin"}]}"#)
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);

    handle.shutdown().await.unwrap();
}

async fn spawn_http_stub(status: u16, body: &'static str, content_type: &'static str) -> u16 {
    use axum::body::Body;
    use axum::http::{header, StatusCode};
    use axum::response::Response;
    use axum::Router;

    let app = Router::new().fallback(move || async move {
        Response::builder()
            .status(StatusCode::from_u16(status).unwrap())
            .header(header::CONTENT_TYPE, content_type)
            .body(Body::from(body))
            .unwrap()
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    port
}

fn sample_task() -> NewDownloadTask {
    NewDownloadTask {
        download_source: DownloadCredentialsFromIntegration::http("https://example.com/a.bin"),
        folder: None,
        name: None,
        queue_id: None,
        category_id: None,
        start_download: true,
        start_queue: false,
    }
}

#[test]
fn bridge_client_default_local_targets_default_port() {
    let client = BridgeClient::default_local().unwrap();
    assert_eq!(client.port(), 15151);
    assert_eq!(client.base_url(), "http://127.0.0.1:15151");
}

#[tokio::test]
async fn bridge_client_reports_offline_server_transport_errors() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);

    let client = BridgeClient::new(port).unwrap();
    assert!(!client.check_server().await);
    assert!(matches!(client.ping().await, Err(BridgeError::Http(_))));
    assert!(matches!(
        client.list_queues().await,
        Err(BridgeError::Http(_))
    ));

    let add = AddDownloadsFromIntegration {
        items: vec![DownloadCredentialsFromIntegration::http(
            "https://example.com/a.bin",
        )],
        options: AddDownloadOptionsFromIntegration::default(),
        request_id: None,
    };
    assert!(matches!(
        client.send_add(&add).await,
        Err(BridgeError::Http(_))
    ));
    assert!(matches!(
        client.start_headless_download(&sample_task()).await,
        Err(BridgeError::Http(_))
    ));
}

#[tokio::test]
async fn bridge_client_maps_non_success_and_invalid_payloads() {
    let port = spawn_http_stub(503, "busy", "text/plain").await;
    let client = BridgeClient::new(port).unwrap();
    assert!(!client.check_server().await);

    match client.ping().await {
        Err(BridgeError::HttpStatus { status, body }) => {
            assert_eq!(status, 503);
            assert_eq!(body, "busy");
        }
        other => panic!("unexpected ping result: {other:?}"),
    }

    let add = AddDownloadsFromIntegration {
        items: vec![],
        options: AddDownloadOptionsFromIntegration::default(),
        request_id: None,
    };
    assert!(matches!(
        client.send_add(&add).await,
        Err(BridgeError::HttpStatus { status: 503, .. })
    ));
    assert!(matches!(
        client.start_headless_download(&sample_task()).await,
        Err(BridgeError::HttpStatus { status: 503, .. })
    ));
    assert!(matches!(
        client.list_queues().await,
        Err(BridgeError::HttpStatus { status: 503, .. })
    ));

    // 200 responses with an unexpected ping body / non-JSON queues body.
    let port = spawn_http_stub(200, "notpong", "text/plain").await;
    let client = BridgeClient::new(port).unwrap();
    assert!(matches!(
        client.ping().await,
        Err(BridgeError::Backend(msg)) if msg.contains("unexpected /ping response")
    ));
    assert!(matches!(
        client.list_queues().await,
        Err(BridgeError::Json(_))
    ));
    assert!(!client.check_server().await);
    assert!(client.send_add(&add).await.is_ok());
    assert!(client.start_headless_download(&sample_task()).await.is_ok());
}

#[tokio::test]
async fn http_backend_adapter_forwards_requests_to_running_server() {
    use axum::body::Body;
    use axum::http::{header, StatusCode};
    use axum::response::Response;
    use axum::routing::{get, post};
    use axum::Router;

    async fn pong() -> &'static str {
        "pong"
    }
    async fn ok() -> &'static str {
        "OK"
    }
    async fn queues() -> Response {
        Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from("[]"))
            .unwrap()
    }

    let app = Router::new()
        .route("/ping", post(pong))
        .route("/add", post(ok))
        .route("/queues", get(queues))
        .route("/start-headless-download", post(ok));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    let client = BridgeClient::new(port).unwrap();
    let adapter = HttpBackendAdapter::new(client.clone());
    assert_eq!(adapter.client().port(), port);
    adapter.ping().await.unwrap();
    assert_eq!(adapter.get_integration_port().await.unwrap(), Some(port));

    let add = AddDownloadsFromIntegration {
        items: vec![DownloadCredentialsFromIntegration::http(
            "https://example.com/a.bin",
        )],
        options: AddDownloadOptionsFromIntegration::default(),
        request_id: Some("req-1".into()),
    };
    adapter.add_download_ui(add).await.unwrap();
    assert_eq!(
        adapter.add_download_headless(sample_task()).await.unwrap(),
        0
    );
    assert!(adapter.list_queues().await.unwrap().is_empty());

    // Offline target: adapter reports no integration port.
    let offline_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let offline_port = offline_listener.local_addr().unwrap().port();
    drop(offline_listener);
    let offline = HttpBackendAdapter::new(BridgeClient::new(offline_port).unwrap());
    assert_eq!(offline.get_integration_port().await.unwrap(), None);
}
