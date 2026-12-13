use super::*;
use std::io::Write;
use std::net::TcpListener;
use std::os::windows::process::CommandExt;
use std::process::Command;
use std::sync::Arc;
use ureq::rustls::pki_types::{CertificateDer, PrivatePkcs8KeyDer};
use ureq::rustls::{ClientConfig, RootCertStore, ServerConfig, ServerConnection, StreamOwned};
use windows::Win32::System::Threading::CREATE_NO_WINDOW;

fn certificates() -> (Arc<ServerConfig>, Arc<ClientConfig>) {
    let dir = tempfile::tempdir().unwrap();
    let openssl = std::env::var_os("MEETYAI_TEST_OPENSSL").unwrap();
    let generate = |args: &[&str]| {
        let status = Command::new(&openssl)
            .args(args)
            .current_dir(dir.path())
            .creation_flags(CREATE_NO_WINDOW.0)
            .output()
            .unwrap()
            .status;
        assert!(status.success());
    };
    generate(&[
        "req",
        "-x509",
        "-newkey",
        "rsa:2048",
        "-nodes",
        "-keyout",
        "key.pem",
        "-outform",
        "DER",
        "-out",
        "cert.der",
        "-days",
        "1",
        "-subj",
        "/CN=localhost",
        "-addext",
        "subjectAltName=IP:127.0.0.1",
        "-addext",
        "basicConstraints=critical,CA:FALSE",
    ]);
    generate(&[
        "pkcs8", "-topk8", "-nocrypt", "-in", "key.pem", "-outform", "DER", "-out", "key.der",
    ]);
    let certificate = CertificateDer::from(std::fs::read(dir.path().join("cert.der")).unwrap());
    let key = PrivatePkcs8KeyDer::from(std::fs::read(dir.path().join("key.der")).unwrap());
    let mut roots = RootCertStore::empty();
    roots.add(certificate.clone()).unwrap();
    let server = ServerConfig::builder()
        .with_no_client_auth()
        .with_single_cert(vec![certificate], key.into())
        .unwrap();
    let client = ClientConfig::builder()
        .with_root_certificates(roots)
        .with_no_client_auth();
    (Arc::new(server), Arc::new(client))
}

fn serve(listener: TcpListener, config: Arc<ServerConfig>) {
    let list = (
        "tools/list",
        "200 OK",
        "result",
        r#"{"tools":[{"name":"lookup","annotations":{"readOnlyHint":true},"inputSchema":{"type":"object","properties":{"query":{"type":"string"}}}}]}"#,
    );
    let responses = [
        (
            "initialize",
            "200 OK",
            "result",
            r#"{"protocolVersion":"2025-06-18","capabilities":{"tools":{}}}"#,
        ),
        ("notifications/initialized", "202 Accepted", "", ""),
        list,
        (
            "tools/call",
            "200 OK",
            "error",
            r#"{"code":-32602,"message":"rejected fixture-only","data":{"value":"test-session"}}"#,
        ),
        list,
        (
            "tools/call",
            "200 OK",
            "result",
            r#"{"content":[{"type":"text","text":"fixture"}]}"#,
        ),
        (
            "tools/call",
            "200 OK",
            "result",
            r#"{"content":[{"type":"text","text":"response test-session"}]}"#,
        ),
        (
            "tools/call",
            "200 OK",
            "result",
            r#"{"content":[{"type":"text","text":"test-"},{"type":"text","text":"session"}]}"#,
        ),
        ("tools/call", "307 Temporary Redirect", "", ""),
    ];
    for (method, status, field, result) in responses {
        let (stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(4)))
            .unwrap();
        let tls = ServerConnection::new(Arc::clone(&config)).unwrap();
        let mut wire = BufReader::new(StreamOwned::new(tls, stream));
        let mut headers = String::new();
        while !headers.ends_with("\r\n\r\n") {
            assert_ne!(wire.read_line(&mut headers).unwrap(), 0);
        }
        let headers = headers.to_ascii_lowercase();
        assert!(headers.starts_with("post /mcp http/1.1"));
        assert!(headers.contains("authorization: bearer fixture-only"));
        if method != "initialize" {
            assert!(headers.contains("mcp-session-id: test-session"));
            assert!(headers.contains("mcp-protocol-version: 2025-06-18"));
        }
        let length: usize = headers
            .lines()
            .find_map(|l| l.strip_prefix("content-length: "))
            .unwrap()
            .parse()
            .unwrap();
        let mut body = vec![0; length];
        wire.read_exact(&mut body).unwrap();
        let value: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(value["method"], method);
        assert!(!value.to_string().contains("fixture-only"));
        if method == "tools/call" {
            assert_eq!(
                value["params"],
                json!({"name":"lookup","arguments":{"query":"fixture"}})
            );
        }
        let mut text = if result.is_empty() {
            String::new()
        } else {
            format!(
                r#"{{"jsonrpc":"2.0","id":{},"{field}":{result}}}"#,
                value["id"]
            )
        };
        let content = if method == "tools/list" {
            text = format!("id: 1\ndata: \n\nevent: message\ndata: {text}\n\n");
            "text/event-stream"
        } else {
            "application/json"
        };
        let redirect = if status.starts_with("307") {
            "Location: /other\r\n"
        } else {
            ""
        };
        let session = if method == "initialize" {
            "Mcp-Session-Id: test-session\r\n"
        } else {
            ""
        };
        write!(wire.get_mut(),"HTTP/1.1 {status}\r\n{redirect}Connection: close\r\n{session}Content-Type: {content}\r\nContent-Length: {}\r\n\r\n{text}",text.len()).unwrap();
        wire.get_mut().flush().unwrap();
    }
}

#[test]
#[ignore = "requires MEETYAI_TEST_OPENSSL to create a temporary local certificate"]
fn https_json_and_sse_use_one_session_and_deny_redirects() {
    let (tls, trust) = certificates();
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let url = format!("https://{}/mcp", listener.local_addr().unwrap());
    let worker = std::thread::spawn(move || serve(listener, tls));
    let server = Server {
        kind: "https".into(),
        url: url.clone(),
        enabled: true,
        allowed_tools: vec!["lookup".into()],
        ..Default::default()
    };
    let transport = Transport::Https(Http {
        agent: http_agent().tls_config(trust).build(),
        url,
        session: None,
    });
    let cancel = AtomicBool::new(false);
    let mut client =
        Client::initialize(transport, Some("fixture-only".into()), &server, &cancel).unwrap();
    let tools = client.tools(&cancel).unwrap();
    assert_eq!(tools.len(), 1);
    let args = json!({"query":"fixture"});
    assert_eq!(
        client.call("lookup", &args, &cancel).unwrap(),
        json!({"isError": true})
    );
    assert_eq!(client.tools(&cancel).unwrap(), tools);
    assert_eq!(
        client.call("lookup", &args, &cancel).unwrap()["content"][0]["text"],
        "fixture"
    );
    for _ in 0..2 {
        assert_eq!(client.call("lookup", &args, &cancel).unwrap_err(), PROTOCOL);
    }
    assert_eq!(client.call("lookup", &args, &cancel).unwrap_err(), HTTP);
    worker.join().unwrap();
}

#[test]
#[ignore = "requires MEETYAI_TEST_OPENSSL to create a temporary local certificate"]
fn cancellation_does_not_wait_for_https_headers_or_body() {
    let (tls, trust) = certificates();
    for prefix in [
        "",
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 100\r\n\r\n{",
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\ndata: ",
    ] {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let transport = Transport::Https(Http {
            agent: http_agent().tls_config(Arc::clone(&trust)).build(),
            url: format!("https://{}/mcp", listener.local_addr().unwrap()),
            session: None,
        });
        let (release, wait) = std::sync::mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let stopped = Arc::clone(&cancel);
        let config = Arc::clone(&tls);
        let worker = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(4)))
                .unwrap();
            let mut wire = StreamOwned::new(ServerConnection::new(config).unwrap(), stream);
            let mut buffer = [0; 8192];
            assert!(wire.read(&mut buffer).unwrap() > 0);
            wire.write_all(prefix.as_bytes()).unwrap();
            wire.flush().unwrap();
            stopped.store(true, Ordering::Release);
            wait.recv_timeout(Duration::from_secs(2))
        });
        let result = Client::initialize(transport, None, &Server::default(), &cancel);
        assert!(matches!(result, Err(ref message) if message == CANCELLED));
        release.send(()).unwrap();
        worker.join().unwrap().unwrap();
    }
}
