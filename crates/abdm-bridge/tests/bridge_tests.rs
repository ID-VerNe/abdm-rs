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
    DownloadCredentialsFromIntegration, HttpBackendAdapter,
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
    async fn add_download_ui(&self, request: AddDownloadsFromIntegration) -> abdm_bridge::Result<()> {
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
        .header("origin", "chrome-extension://bbobopahenonfdgjgaleledndnnfhooj")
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
        let mut writer = TypeSafeStdioProtocol::new(Cursor::new(Vec::<u8>::new()), &mut input_bytes);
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
                    headers: Some(BTreeMap::from([(
                        "Cookie".into(),
                        "sid=xyz".into(),
                    )])),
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

    // Disallowed third-party origins receive no Access-Control-Allow-Origin header.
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
        assert_eq!(resp.status(), 200);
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
