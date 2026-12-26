use super::*;
use crate::{
    api_audit_stream_path, is_retryable_model_system_error, read_api_audit_doc, LocalLLMKeyFile,
};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::thread;
use std::time::{Duration, Instant};

fn local_llm_key_file_path() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../key")
}

fn test_audit_file(label: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!(
        "timem_native_http_{label}_{}_{}.jsonl",
        std::process::id(),
        crate::now_ms()
    ))
}

fn test_http_client() -> HttpModelClient {
    // Local listener fixtures must not depend on the developer or CI host's
    // ambient proxy variables. The dedicated proxy smoke below intentionally
    // uses HttpModelClient::default() to cover production proxy discovery.
    HttpModelClient::without_environment_proxy()
}

fn call_model(
    config: &ModelServiceConfig,
    prompt: &str,
    audit_file: &std::path::Path,
) -> Result<LlmResponse, String> {
    test_http_client().call_model(config, prompt, audit_file, &mut || false)
}

fn call_model_with_cancel(
    config: &ModelServiceConfig,
    prompt: &str,
    audit_file: &std::path::Path,
    should_cancel: &mut dyn FnMut() -> bool,
) -> Result<LlmResponse, String> {
    test_http_client().call_model(config, prompt, audit_file, should_cancel)
}

fn success_body(content: &str) -> String {
    serde_json::json!({
        "choices": [{"message": {"content": content}, "finish_reason": "stop"}],
        "usage": {"prompt_tokens": 1, "completion_tokens": 1, "total_tokens": 2}
    })
    .to_string()
}

fn local_config(addr: std::net::SocketAddr, timeout_secs: u64) -> ModelServiceConfig {
    let mut config = LocalLLMKeyFile {
        api_key: "native-http-test-key".to_string(),
        available_models: vec!["native-http-test-model".to_string()],
    }
    .to_model_service_config("native-http-test-model");
    config.base_url = format!("http://{addr}/v1");
    config.timeout_secs = timeout_secs;
    config
}

#[test]
fn cancellation_interrupts_waiting_for_response_headers() {
    let listener = match TcpListener::bind("127.0.0.1:0") {
        Ok(listener) => listener,
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => return,
        Err(error) => panic!("local test server bind failed: {error}"),
    };
    let addr = listener.local_addr().unwrap();
    thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let _ = read_http_request(&mut stream);
        thread::sleep(Duration::from_secs(5));
    });

    let config = local_config(addr, 10);
    let audit_file = test_audit_file("cancel");
    let cancel_after = Instant::now() + Duration::from_millis(80);
    let started = Instant::now();
    let error = call_model_with_cancel(&config, "cancel me", &audit_file, &mut || {
        Instant::now() >= cancel_after
    })
    .unwrap_err();

    assert_eq!(error, "cancelled_by_user");
    // The stub server sleeps 5s before any response and the request timeout
    // is 10s, so a genuine cancellation must return before the server could
    // ever answer. The bound only has to stay under that 5s sleep: with the
    // full suite running in parallel, thread starvation can delay the cancel
    // checks well past 4s (observed repeatedly on a loaded machine), so 5s
    // keeps the proof (still before the server's first possible response and
    // far under the 10s request timeout) while tolerating the starvation.
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "native HTTP cancellation took {:?}",
        started.elapsed()
    );
    let _ = std::fs::remove_file(audit_file);
}

#[test]
fn connection_closed_before_response_headers_is_retryable_network_error() {
    let listener = match TcpListener::bind("127.0.0.1:0") {
        Ok(listener) => listener,
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => return,
        Err(error) => panic!("local test server bind failed: {error}"),
    };
    let addr = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let request = read_http_request(&mut stream);
        assert!(!request.is_empty());
        // Drop the socket without sending an HTTP status line or headers.
    });

    let config = local_config(addr, 2);
    let audit_file = test_audit_file("closed-before-headers");
    let error = call_model(&config, "retry this transport failure", &audit_file).unwrap_err();
    assert!(
        error.starts_with("model_network_error: stage=response_headers"),
        "{error}"
    );
    assert!(is_retryable_model_system_error(&error), "{error}");
    server.join().unwrap();
    let _ = std::fs::remove_file(audit_file);
}

#[test]
fn response_body_connection_close_is_retryable_body_error() {
    let listener = match TcpListener::bind("127.0.0.1:0") {
        Ok(listener) => listener,
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => return,
        Err(error) => panic!("local test server bind failed: {error}"),
    };
    let addr = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let _ = read_http_request(&mut stream);
        stream
            .write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 100\r\nConnection: close\r\n\r\n{",
            )
            .unwrap();
        stream.flush().unwrap();
    });

    let config = local_config(addr, 2);
    let audit_file = test_audit_file("closed-response-body");
    let error = call_model(&config, "retry truncated body", &audit_file).unwrap_err();
    assert!(
        error.starts_with("model_body_error: stage=response_body"),
        "{error}"
    );
    assert!(is_retryable_model_system_error(&error), "{error}");
    server.join().unwrap();
    let _ = std::fs::remove_file(audit_file);
}

#[test]
fn transport_failure_markers_exclude_permanent_request_and_tls_errors() {
    for transient in [
        "can't assign requested address (os error 49)",
        "cannot assign requested address (os error 99)",
        "address not available (os error 10049)",
        "EADDRNOTAVAIL while opening socket",
        "connection closed before message completed",
        "connection reset by peer",
        "broken pipe",
        "unexpected eof while reading response",
        "unexpected end of file",
        "incomplete message",
        "http2 framing layer failure",
        "h2 protocol error",
    ] {
        assert!(is_transient_connection_failure(transient), "{transient}");
    }
    for kind in [
        std::io::ErrorKind::AddrNotAvailable,
        std::io::ErrorKind::BrokenPipe,
        std::io::ErrorKind::ConnectionAborted,
        std::io::ErrorKind::ConnectionRefused,
        std::io::ErrorKind::ConnectionReset,
        std::io::ErrorKind::Interrupted,
        std::io::ErrorKind::NotConnected,
        std::io::ErrorKind::TimedOut,
        std::io::ErrorKind::UnexpectedEof,
        std::io::ErrorKind::WouldBlock,
    ] {
        let error = std::io::Error::from(kind);
        assert!(has_retryable_socket_error(&error), "{kind:?}");
    }
    let invalid_input = std::io::Error::from(std::io::ErrorKind::InvalidInput);
    assert!(!has_retryable_socket_error(&invalid_input));

    for permanent in [
        "builder error: invalid header value",
        "relative url without a base",
        "invalid peer certificate: unknown issuer",
        "dns lookup failed",
        "proxy authentication required",
    ] {
        assert!(!is_transient_connection_failure(permanent), "{permanent}");
    }
}

#[test]
fn native_http_sends_custom_headers_and_json_body() {
    let listener = match TcpListener::bind("127.0.0.1:0") {
        Ok(listener) => listener,
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => return,
        Err(error) => panic!("local test server bind failed: {error}"),
    };
    let addr = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let request = read_http_request(&mut stream);
        let body = success_body("ok");
        stream
            .write_all(&http_json_response("200 OK", &body))
            .unwrap();
        request
    });

    let mut config = local_config(addr, 2);
    config.http_headers.insert(
        "X-Signature".to_string(),
        "quoted=\"yes\"; path=C:\\tmp; city=东京".to_string(),
    );
    let audit_file = test_audit_file("headers");
    let response = call_model(&config, "private prompt body", &audit_file).unwrap();
    assert_eq!(response.content, "ok");

    let captured = server.join().unwrap();
    let captured_lower = captured.to_lowercase();
    assert!(captured_lower.contains("authorization: bearer native-http-test-key"));
    assert!(captured_lower.contains("x-signature: quoted=\"yes\"; path=c:\\tmp; city=东京"));
    assert!(captured.contains("private prompt body"));
    assert!(captured.contains(r#""model":"native-http-test-model""#));
    let _ = std::fs::remove_file(audit_file);
}

#[test]
fn two_megabyte_model_body_reaches_http_server_intact() {
    let listener = match TcpListener::bind("127.0.0.1:0") {
        Ok(listener) => listener,
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => return,
        Err(error) => panic!("local test server bind failed: {error}"),
    };
    let addr = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let request = read_http_request(&mut stream);
        let body = success_body("large-ok");
        stream
            .write_all(&http_json_response("200 OK", &body))
            .unwrap();
        request
    });

    let config = local_config(addr, 5);
    let marker = "large-body-tail-marker";
    let prompt = format!("{}{}", "x".repeat(2 * 1024 * 1024), marker);
    let audit_file = test_audit_file("large");
    let response = call_model(&config, &prompt, &audit_file).unwrap();
    assert_eq!(response.content, "large-ok");

    let captured = server.join().unwrap();
    let (_, captured_body) = captured.split_once("\r\n\r\n").unwrap();
    assert!(captured_body.len() > 2 * 1024 * 1024);
    assert!(captured_body.contains(marker));
    assert!(captured_body.contains(r#""model":"native-http-test-model""#));
    let _ = std::fs::remove_file(audit_file);
}

#[test]
fn progressing_response_may_outlive_configured_timeout() {
    let listener = match TcpListener::bind("127.0.0.1:0") {
        Ok(listener) => listener,
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => return,
        Err(error) => panic!("local test server bind failed: {error}"),
    };
    let addr = listener.local_addr().unwrap();
    let body = success_body("progress-ok");
    let split_one = body.len() / 3;
    let split_two = split_one * 2;
    let body_bytes = body.as_bytes();
    let pieces = vec![
        body_bytes[..split_one].to_vec(),
        body_bytes[split_one..split_two].to_vec(),
        body_bytes[split_two..].to_vec(),
    ];
    let body_len = body.len();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let _ = read_http_request(&mut stream);
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {body_len}\r\nConnection: close\r\n\r\n"
        )
        .unwrap();
        for piece in pieces {
            stream.write_all(&piece).unwrap();
            stream.flush().unwrap();
            thread::sleep(Duration::from_millis(600));
        }
    });

    let config = local_config(addr, 1);
    let audit_file = test_audit_file("progress");
    let started = Instant::now();
    let response = call_model(&config, "slow but progressing", &audit_file).unwrap();
    assert_eq!(response.content, "progress-ok");
    assert!(started.elapsed() > Duration::from_secs(1));
    server.join().unwrap();
    let _ = std::fs::remove_file(audit_file);
}

#[test]
fn stalled_response_hits_configured_inactivity_timeout() {
    let listener = match TcpListener::bind("127.0.0.1:0") {
        Ok(listener) => listener,
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => return,
        Err(error) => panic!("local test server bind failed: {error}"),
    };
    let addr = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let _ = read_http_request(&mut stream);
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\nConnection: close\r\n\r\n{")
            .unwrap();
        stream.flush().unwrap();
        thread::sleep(Duration::from_millis(1300));
    });

    let config = local_config(addr, 1);
    let audit_file = test_audit_file("stall");
    let error = call_model(&config, "stall", &audit_file).unwrap_err();
    assert_eq!(
        error,
        "model_timeout: stage=response_body no progress for 1 seconds"
    );
    server.join().unwrap();
    let _ = std::fs::remove_file(audit_file);
}

#[test]
fn adaptive_timeout_grows_with_estimated_input_tokens() {
    assert_eq!(effective_model_timeout_secs(120, 0), 120);
    assert_eq!(effective_model_timeout_secs(120, 19_999), 120);
    assert_eq!(effective_model_timeout_secs(120, 20_000), 130);
    assert_eq!(effective_model_timeout_secs(120, 176_325), 200);
    assert_eq!(effective_model_timeout_secs(120, 180_000), 210);
    assert_eq!(effective_model_timeout_secs(120, 300_000), 270);
    assert_eq!(effective_model_timeout_secs(120, 359_999), 290);
    assert_eq!(effective_model_timeout_secs(120, 360_000), 300);
    assert_eq!(effective_model_timeout_secs(120, u64::MAX), 300);
}

#[test]
fn adaptive_timeout_never_shortens_an_explicit_larger_base() {
    assert_eq!(effective_model_timeout_secs(600, 0), 600);
    assert_eq!(effective_model_timeout_secs(600, 400_000), 600);
    assert_eq!(effective_model_timeout_secs(300, 0), 300);
    assert_eq!(effective_model_timeout_secs(290, 0), 290);
    assert_eq!(effective_model_timeout_secs(290, 60_000), 300);
}

#[test]
fn request_input_token_estimate_counts_text_content_not_json_syntax() {
    assert_eq!(estimate_text_tokens(""), 0);
    let ascii = "a".repeat(400);
    assert_eq!(estimate_text_tokens(&ascii), 100);
    let wide = "中".repeat(100);
    assert_eq!(estimate_text_tokens(&wide), 100);
    let body = serde_json::json!({
        "model": "m",
        "messages": [{"role": "user", "content": "中".repeat(100)}],
    });
    let expected = estimate_text_tokens("model")
        + estimate_text_tokens("m")
        + estimate_text_tokens("messages")
        + estimate_text_tokens("role")
        + estimate_text_tokens("user")
        + estimate_text_tokens("content")
        + 100;
    assert_eq!(estimate_request_input_tokens(&body), expected);
}

#[test]
fn large_input_extends_the_inactivity_budget_for_response_headers() {
    let listener = match TcpListener::bind("127.0.0.1:0") {
        Ok(listener) => listener,
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => return,
        Err(error) => panic!("local test server bind failed: {error}"),
    };
    let addr = listener.local_addr().unwrap();
    let body = success_body("slow-first-byte");
    let body_len = body.len();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let _ = read_http_request(&mut stream);
        // Longer than the configured one-second base, shorter than the
        // adaptive budget an input above 20K estimated tokens earns.
        thread::sleep(Duration::from_millis(1500));
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {body_len}\r\nConnection: close\r\n\r\n{body}"
        )
        .unwrap();
        stream.flush().unwrap();
    });

    let config = local_config(addr, 1);
    let audit_file = test_audit_file("adaptive-timeout");
    let prompt = "x".repeat(80_000);
    let response = call_model(&config, &prompt, &audit_file).unwrap();
    assert_eq!(response.content, "slow-first-byte");
    server.join().unwrap();

    let audit = read_api_audit_doc(&api_audit_stream_path(&audit_file)).unwrap();
    let request = audit["events"]
        .as_array()
        .unwrap()
        .iter()
        .find(|event| event["type"] == "llm_request")
        .unwrap();
    let estimated = request["estimated_input_tokens"].as_u64().unwrap();
    // The static prompt and tool schemas already contribute input tokens, so
    // the assertion anchors on the recorded estimate rather than a fixed step.
    assert!(estimated >= 20_000, "{request}");
    assert_eq!(
        request["timeout_secs"],
        effective_model_timeout_secs(1, estimated)
    );
    assert!(request["timeout_secs"].as_u64().unwrap() >= 11, "{request}");
    let _ = std::fs::remove_file(audit_file);
}

#[test]
fn declared_oversized_response_is_rejected_before_body_read() {
    let listener = match TcpListener::bind("127.0.0.1:0") {
        Ok(listener) => listener,
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => return,
        Err(error) => panic!("local test server bind failed: {error}"),
    };
    let addr = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let _ = read_http_request(&mut stream);
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            MAX_MODEL_RESPONSE_BYTES + 1
        )
        .unwrap();
        stream.flush().unwrap();
    });

    let config = local_config(addr, 2);
    let audit_file = test_audit_file("declared-oversized-response");
    let error = call_model(&config, "oversized", &audit_file).unwrap_err();
    assert_eq!(error, model_response_too_large());
    server.join().unwrap();
    let _ = std::fs::remove_file(audit_file);
}

#[test]
fn streaming_response_is_rejected_when_accumulated_body_crosses_limit() {
    let listener = match TcpListener::bind("127.0.0.1:0") {
        Ok(listener) => listener,
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => return,
        Err(error) => panic!("local test server bind failed: {error}"),
    };
    let addr = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_write_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let _ = read_http_request(&mut stream);
        stream
            .write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n",
            )
            .unwrap();
        let chunk = vec![b'x'; 1024 * 1024];
        // Exceed socket buffering as well as the model-body limit. The peer
        // must close on rejection, not leave this writer blocked until the
        // cached current-thread runtime happens to run another request.
        for _ in 0..4 * MAX_MODEL_RESPONSE_BYTES / chunk.len() {
            if let Err(error) = stream.write_all(&chunk) {
                assert!(
                    matches!(
                        error.kind(),
                        std::io::ErrorKind::BrokenPipe
                            | std::io::ErrorKind::ConnectionReset
                            | std::io::ErrorKind::ConnectionAborted
                    ),
                    "rejected response did not close its connection: {error:?}"
                );
                return listener;
            }
        }
        panic!("oversized response writer never observed connection closure");
    });

    let config = local_config(addr, 5);
    let audit_file = test_audit_file("streaming-oversized-response");
    let mut client = test_http_client();
    let error = client
        .call_model(&config, "oversized stream", &audit_file, &mut || false)
        .unwrap_err();
    assert_eq!(error, model_response_too_large());
    let listener = server.join().unwrap();
    // The same public client remains usable after retiring the failed
    // connection; successful requests still have separate keep-alive coverage.
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let _ = read_http_request(&mut stream);
        stream
            .write_all(&http_json_response("200 OK", &success_body("recovered")))
            .unwrap();
    });
    let response = client
        .call_model(&config, "try again", &audit_file, &mut || false)
        .unwrap();
    assert_eq!(response.content, "recovered");
    server.join().unwrap();
    let _ = std::fs::remove_file(audit_file);
}

#[test]
fn malformed_endpoint_is_a_request_url_error() {
    let mut config = local_config("127.0.0.1:1".parse().unwrap(), 2);
    config.base_url = "http://[invalid-host".to_string();
    let audit_file = test_audit_file("network-error");
    let error = call_model(&config, "invalid endpoint", &audit_file).unwrap_err();
    assert!(error.starts_with("model_request_url_error:"), "{error}");
    let _ = std::fs::remove_file(audit_file);
}

fn read_http_request(stream: &mut impl Read) -> String {
    let mut request = Vec::new();
    let mut buffer = [0_u8; 4096];
    let mut expected_len = None;

    loop {
        let read = stream.read(&mut buffer).unwrap();
        if read == 0 {
            break;
        }
        request.extend_from_slice(&buffer[..read]);

        if expected_len.is_none() {
            if let Some(header_end) = request.windows(4).position(|part| part == b"\r\n\r\n") {
                let headers = String::from_utf8_lossy(&request[..header_end]);
                let content_len = headers
                    .lines()
                    .find_map(|line| {
                        let (name, value) = line.split_once(':')?;
                        name.eq_ignore_ascii_case("content-length")
                            .then(|| value.trim().parse::<usize>().ok())
                            .flatten()
                    })
                    .unwrap_or(0);
                expected_len = Some(header_end + 4 + content_len);
            }
        }

        if expected_len.is_some_and(|length| request.len() >= length) {
            break;
        }
    }

    String::from_utf8_lossy(&request).to_string()
}

fn http_json_response(status: &str, body: &str) -> Vec<u8> {
    format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .into_bytes()
}

#[test]
fn explicit_cache_schema_rejection_retries_once_without_cache_control() {
    let listener = match TcpListener::bind("127.0.0.1:0") {
        Ok(listener) => listener,
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => return,
        Err(error) => panic!("local test server bind failed: {error}"),
    };
    let addr = listener.local_addr().unwrap();

    let server = thread::spawn(move || {
        let mut requests = Vec::new();

        let (mut first, _) = listener.accept().unwrap();
        requests.push(read_http_request(&mut first));
        let first_body = r#"{"error":{"message":"Unknown field cache_control is not permitted"}}"#;
        first
            .write_all(&http_json_response("400 Bad Request", first_body))
            .unwrap();

        let (mut second, _) = listener.accept().unwrap();
        requests.push(read_http_request(&mut second));
        let second_body = r#"{
            "choices":[{"message":{"content":"ok"},"finish_reason":"stop"}],
            "usage":{"prompt_tokens":10,"completion_tokens":1,"total_tokens":11}
        }"#;
        second
            .write_all(&http_json_response("200 OK", second_body))
            .unwrap();

        requests
    });

    let mut config = LocalLLMKeyFile {
        api_key: "test-key".to_string(),
        available_models: vec!["test-model".to_string()],
    }
    .to_model_service_config("test-model");
    config.base_url = format!("http://{addr}/v1");
    config.openai_compatible.cache_mode = OpenAiCompatibleCacheMode::Ephemeral;

    let audit_file = std::env::temp_dir().join(format!(
        "timem_cache_fallback_audit_{}_{}.jsonl",
        std::process::id(),
        crate::now_ms()
    ));
    let _ = std::fs::remove_file(&audit_file);

    let response = call_model(
        &config,
        "[BEGIN SYSTEM PROMPT]\nstable prefix\n[END SYSTEM PROMPT]",
        &audit_file,
    )
    .unwrap();
    assert_eq!(response.content, "ok");

    let requests = server.join().unwrap();
    assert_eq!(requests.len(), 2);
    assert!(requests[0].contains(r#""cache_control""#));
    assert!(!requests[1].contains(r#""cache_control""#));

    let audit = read_api_audit_doc(&api_audit_stream_path(&audit_file)).unwrap();
    let request_events = audit["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|event| event["type"] == "llm_request")
        .collect::<Vec<_>>();
    assert_eq!(request_events.len(), 2);
    assert_eq!(request_events[0]["prompt_cache_wire"]["mode"], "ephemeral");
    assert!(
        request_events[0]["prompt_cache_wire"]["mark_count"]
            .as_u64()
            .unwrap()
            > 0
    );
    assert_eq!(request_events[0]["prompt_cache_wire"]["fallback"], false);
    assert_eq!(
        request_events[1]["prompt_cache_wire"]["mode"],
        "auto-fallback"
    );
    assert_eq!(request_events[1]["prompt_cache_wire"]["mark_count"], 0);
    assert_eq!(request_events[1]["prompt_cache_wire"]["fallback"], true);

    let _ = std::fs::remove_file(audit_file);
}

#[test]
fn unrelated_client_error_does_not_retry_without_cache_control() {
    let listener = match TcpListener::bind("127.0.0.1:0") {
        Ok(listener) => listener,
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => return,
        Err(error) => panic!("local test server bind failed: {error}"),
    };
    let addr = listener.local_addr().unwrap();

    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let request = read_http_request(&mut stream);
        let body = r#"{"error":{"message":"Invalid API key"}}"#;
        stream
            .write_all(&http_json_response("401 Unauthorized", body))
            .unwrap();
        request
    });

    let mut config = LocalLLMKeyFile {
        api_key: "test-key".to_string(),
        available_models: vec!["test-model".to_string()],
    }
    .to_model_service_config("test-model");
    config.base_url = format!("http://{addr}/v1");
    config.openai_compatible.cache_mode = OpenAiCompatibleCacheMode::Ephemeral;

    let audit_file = std::env::temp_dir().join(format!(
        "timem_cache_no_fallback_audit_{}_{}.jsonl",
        std::process::id(),
        crate::now_ms()
    ));
    let _ = std::fs::remove_file(&audit_file);

    let error = call_model(
        &config,
        "[BEGIN SYSTEM PROMPT]\nstable prefix\n[END SYSTEM PROMPT]",
        &audit_file,
    )
    .unwrap_err();
    assert!(error.starts_with("model_http_401[authentication]:"));

    let request = server.join().unwrap();
    assert!(request.contains(r#""cache_control""#));

    let audit = read_api_audit_doc(&api_audit_stream_path(&audit_file)).unwrap();
    let request_count = audit["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|event| event["type"] == "llm_request")
        .count();
    assert_eq!(request_count, 1);

    let _ = std::fs::remove_file(audit_file);
}

#[test]
#[ignore = "requires rust/key with a real Aliyun-compatible API key and network access"]
fn real_aliyun_model_from_key_file_returns_usage_and_text() {
    let key_file = LocalLLMKeyFile::load(&local_llm_key_file_path()).unwrap();
    let model = key_file.random_model().to_string();
    let config = key_file.to_model_service_config(&model);
    let mut audit_file = std::env::temp_dir();
    audit_file.push(format!(
        "timem_real_llm_{}_{}.jsonl",
        model.replace('/', "_"),
        std::process::id()
    ));
    let _ = std::fs::remove_file(&audit_file);

    let response = call_model(
            &config,
            r#"Return exactly this JSON object and no markdown: {"status":"finished","final_answer":"pong"}"#,
            &audit_file,
        )
        .unwrap();

    assert_eq!(response.model_name, model);
    assert!(response.content.contains("free_talk") || response.content.contains("pong"));
    assert!(response.usage.llm_calls >= 1);
    assert!(response.usage.prompt_tokens > 0 || response.usage.total_tokens > 0);

    let audit_text = std::fs::read_to_string(&audit_file).unwrap();
    assert!(audit_text.contains("llm_request"));
    assert!(audit_text.contains("llm_response"));
    assert!(!audit_text.contains(&key_file.api_key));
    let _ = std::fs::remove_file(audit_file);
}

fn http_redirect_response(location: &str) -> Vec<u8> {
    format!("HTTP/1.1 307 Temporary Redirect\r\nLocation: {location}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").into_bytes()
}

#[test]
fn cross_origin_redirect_strips_sensitive_headers_when_enabled() {
    let source = match TcpListener::bind("127.0.0.1:0") {
        Ok(listener) => listener,
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => return,
        Err(error) => panic!("bind failed: {error}"),
    };
    let target = TcpListener::bind("127.0.0.1:0").unwrap();
    let source_addr = source.local_addr().unwrap();
    let target_addr = target.local_addr().unwrap();
    let redirector = thread::spawn(move || {
        let (mut stream, _) = source.accept().unwrap();
        let _ = read_http_request(&mut stream);
        stream
            .write_all(&http_redirect_response(&format!(
                "http://{target_addr}/v1/target"
            )))
            .unwrap();
    });
    let receiver = thread::spawn(move || {
        let (mut stream, _) = target.accept().unwrap();
        let request = read_http_request(&mut stream);
        let body = success_body("redirect-ok");
        stream
            .write_all(&http_json_response("200 OK", &body))
            .unwrap();
        request
    });
    let mut config = local_config(source_addr, 2);
    config.http_transport.allow_cross_origin_redirects = true;
    config
        .http_headers
        .insert("X-Tenant".into(), "secret-tenant".into());
    let audit = test_audit_file("cross-origin-strip");
    assert_eq!(
        call_model(&config, "redirect", &audit).unwrap().content,
        "redirect-ok"
    );
    redirector.join().unwrap();
    let request = receiver.join().unwrap().to_ascii_lowercase();
    assert!(!request.contains("authorization:"));
    assert!(!request.contains("x-tenant:"));
    assert!(request.contains("content-type: application/json"));
    let _ = std::fs::remove_file(audit);
}

#[test]
fn cross_origin_redirect_is_blocked_before_target_contact_by_default() {
    let source = match TcpListener::bind("127.0.0.1:0") {
        Ok(listener) => listener,
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => return,
        Err(error) => panic!("bind failed: {error}"),
    };
    let target = TcpListener::bind("127.0.0.1:0").unwrap();
    target.set_nonblocking(true).unwrap();
    let source_addr = source.local_addr().unwrap();
    let target_addr = target.local_addr().unwrap();
    let redirector = thread::spawn(move || {
        let (mut stream, _) = source.accept().unwrap();
        let _ = read_http_request(&mut stream);
        stream
            .write_all(&http_redirect_response(&format!(
                "http://{target_addr}/v1/target"
            )))
            .unwrap();
    });
    let config = local_config(source_addr, 2);
    let audit = test_audit_file("cross-origin-block");
    let error = call_model(&config, "redirect", &audit).unwrap_err();
    assert!(error.starts_with("model_redirect_blocked:"), "{error}");
    redirector.join().unwrap();
    thread::sleep(Duration::from_millis(30));
    assert!(
        matches!(target.accept(), Err(error) if error.kind() == std::io::ErrorKind::WouldBlock)
    );
    let _ = std::fs::remove_file(audit);
}

#[test]
fn oversized_request_is_rejected_before_connecting() {
    let listener = match TcpListener::bind("127.0.0.1:0") {
        Ok(listener) => listener,
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => return,
        Err(error) => panic!("bind failed: {error}"),
    };
    listener.set_nonblocking(true).unwrap();
    let config = local_config(listener.local_addr().unwrap(), 2);
    let audit = test_audit_file("oversized-request");
    let error =
        call_model(&config, &"x".repeat(MAX_MODEL_REQUEST_BYTES + 1024), &audit).unwrap_err();
    assert_eq!(error, model_request_too_large());
    assert!(
        matches!(listener.accept(), Err(error) if error.kind() == std::io::ErrorKind::WouldBlock)
    );
    let _ = std::fs::remove_file(audit);
}

#[test]
fn response_audit_contains_sanitized_transport_metrics() {
    let listener = match TcpListener::bind("127.0.0.1:0") {
        Ok(listener) => listener,
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => return,
        Err(error) => panic!("bind failed: {error}"),
    };
    let addr = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let _ = read_http_request(&mut stream);
        let body = success_body("audit-ok");
        write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nX-Request-Id: request-123\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
    });
    let config = local_config(addr, 2);
    let audit = test_audit_file("transport-metrics");
    call_model(&config, "audit", &audit).unwrap();
    server.join().unwrap();
    let stream_path = api_audit_stream_path(&audit);
    let document = read_api_audit_doc(&stream_path).unwrap();
    let events = document["events"].as_array().unwrap();
    let transport = events
        .iter()
        .find_map(|event| event.get("transport"))
        .unwrap();
    assert_eq!(transport["request_id"], "request-123");
    assert!(transport["ttfb_ms"].is_u64());
    assert!(transport["elapsed_ms"].is_u64());
    assert!(transport["response_bytes"].as_u64().unwrap() > 0);
    assert!(!document.to_string().contains("native-http-test-key"));
    let _ = std::fs::remove_file(audit);
    let _ = std::fs::remove_file(stream_path);
}

#[test]
fn private_ca_enables_self_signed_https_endpoint() {
    use rcgen::{Certificate as GeneratedCertificate, CertificateParams, SanType};
    use rustls::{
        Certificate as RustlsCertificate, PrivateKey, ServerConfig, ServerConnection, StreamOwned,
    };
    use std::net::IpAddr;
    use std::sync::Arc;

    let mut params = CertificateParams::new(vec!["localhost".to_string()]);
    params
        .subject_alt_names
        .push(SanType::IpAddress(IpAddr::from([127, 0, 0, 1])));
    let generated = GeneratedCertificate::from_params(params).unwrap();
    let certificate_der = generated.serialize_der().unwrap();
    let certificate_pem = generated.serialize_pem().unwrap();
    let private_key = PrivateKey(generated.serialize_private_key_der());
    let server_config = Arc::new(
        ServerConfig::builder()
            .with_safe_defaults()
            .with_no_client_auth()
            .with_single_cert(vec![RustlsCertificate(certificate_der)], private_key)
            .unwrap(),
    );
    let listener = match TcpListener::bind("127.0.0.1:0") {
        Ok(listener) => listener,
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => return,
        Err(error) => panic!("bind failed: {error}"),
    };
    let addr = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        let mut successful_requests = 0;
        for _ in 0..2 {
            let (tcp, _) = listener.accept().unwrap();
            let connection = ServerConnection::new(server_config.clone()).unwrap();
            let mut tls = StreamOwned::new(connection, tcp);
            match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                read_http_request(&mut tls)
            })) {
                Ok(request) if !request.is_empty() => {
                    successful_requests += 1;
                    let body = success_body("private-ca-ok");
                    tls.write_all(&http_json_response("200 OK", &body)).unwrap();
                }
                _ => {}
            }
        }
        successful_requests
    });

    let mut config = local_config(addr, 2);
    config.base_url = format!("https://{addr}/v1");
    let audit_without_ca = test_audit_file("private-ca-missing");
    let error = call_model(&config, "tls", &audit_without_ca).unwrap_err();
    assert!(error.starts_with("model_tls_error:"), "{error}");

    config.http_transport.private_ca_pem = Some(certificate_pem);
    let audit_with_ca = test_audit_file("private-ca-configured");
    let response = call_model(&config, "tls", &audit_with_ca).unwrap();
    assert_eq!(response.content, "private-ca-ok");
    assert_eq!(server.join().unwrap(), 1);
    let _ = std::fs::remove_file(audit_without_ca);
    let _ = std::fs::remove_file(audit_with_ca);
}

#[test]
fn native_http_client_reuses_keep_alive_connection() {
    let listener = match TcpListener::bind("127.0.0.1:0") {
        Ok(listener) => listener,
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => return,
        Err(error) => panic!("bind failed: {error}"),
    };
    let addr = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        for content in ["first", "second"] {
            let request = read_http_request(&mut stream);
            assert!(!request.is_empty());
            let body = success_body(content);
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: keep-alive\r\n\r\n{body}", body.len()).unwrap();
            stream.flush().unwrap();
        }
        listener.set_nonblocking(true).unwrap();
        thread::sleep(Duration::from_millis(30));
        matches!(listener.accept(), Err(error) if error.kind() == std::io::ErrorKind::WouldBlock)
    });
    let config = local_config(addr, 2);
    let mut client = test_http_client();
    let first_audit = test_audit_file("reuse-first");
    let second_audit = test_audit_file("reuse-second");
    assert_eq!(
        client
            .call_model(&config, "one", &first_audit, &mut || false)
            .unwrap()
            .content,
        "first"
    );
    assert_eq!(
        client
            .call_model(&config, "two", &second_audit, &mut || false)
            .unwrap()
            .content,
        "second"
    );
    assert!(
        server.join().unwrap(),
        "client opened an unexpected second TCP connection"
    );
    let _ = std::fs::remove_file(first_audit);
    let _ = std::fs::remove_file(second_audit);
}

#[test]
#[ignore = "mutates process proxy environment; run serially"]
fn proxy_and_no_proxy_environment_smoke() {
    use std::collections::BTreeMap;
    use std::sync::{Mutex, OnceLock};

    static ENV_LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    let _guard = ENV_LOCK.get_or_init(|| Mutex::new(())).lock().unwrap();
    const KEYS: &[&str] = &[
        "HTTP_PROXY",
        "http_proxy",
        "HTTPS_PROXY",
        "https_proxy",
        "ALL_PROXY",
        "all_proxy",
        "NO_PROXY",
        "no_proxy",
    ];
    struct RestoreEnv(BTreeMap<&'static str, Option<String>>);
    impl Drop for RestoreEnv {
        fn drop(&mut self) {
            for (key, value) in &self.0 {
                match value {
                    Some(value) => std::env::set_var(key, value),
                    None => std::env::remove_var(key),
                }
            }
        }
    }
    let _restore = RestoreEnv(
        KEYS.iter()
            .map(|key| (*key, std::env::var(key).ok()))
            .collect(),
    );
    for key in KEYS {
        std::env::remove_var(key);
    }

    let proxy_port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let target = TcpListener::bind("127.0.0.1:0").unwrap();
    target.set_nonblocking(true).unwrap();
    let target_addr = target.local_addr().unwrap();
    for key in ["HTTP_PROXY", "http_proxy"] {
        std::env::set_var(key, format!("http://127.0.0.1:{proxy_port}"));
    }

    let config = local_config(target_addr, 1);
    let proxy_audit = test_audit_file("proxy-smoke");
    let proxy_error = HttpModelClient::default()
        .call_model(&config, "proxy", &proxy_audit, &mut || false)
        .unwrap_err();
    assert!(
        proxy_error.starts_with("model_connect_error:")
            || proxy_error.starts_with("model_proxy_error:"),
        "{proxy_error}"
    );
    assert!(
        matches!(target.accept(), Err(error) if error.kind() == std::io::ErrorKind::WouldBlock)
    );

    for key in ["NO_PROXY", "no_proxy"] {
        std::env::set_var(key, "127.0.0.1,localhost");
    }
    let no_proxy_audit = test_audit_file("no-proxy-smoke");
    let no_proxy_error = HttpModelClient::default()
        .call_model(&config, "no proxy", &no_proxy_audit, &mut || false)
        .unwrap_err();
    assert!(
        no_proxy_error.starts_with("model_timeout: stage=response_headers"),
        "{no_proxy_error}"
    );
    assert!(target.accept().is_ok(), "NO_PROXY did not bypass the proxy");
    let _ = std::fs::remove_file(proxy_audit);
    let _ = std::fs::remove_file(no_proxy_audit);
}

#[test]
fn provisional_content_arrives_before_server_can_finish_response() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let (observed_tx, observed_rx) = std::sync::mpsc::channel();
    let first = "data: {\"choices\":[{\"delta\":{\"content\":\"early\"}}]}\n\n";
    let last = "data: [DONE]\n\n";
    let server = thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        read_http_request(&mut socket);
        write!(socket, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", first.len() + last.len(), first).unwrap();
        socket.flush().unwrap();
        // A causal handshake, not a timing assertion: completion is withheld
        // until the transport observer has received the first content.
        observed_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        socket.write_all(last.as_bytes()).unwrap();
    });
    let config = local_config(addr, 10);
    let request = prepare_model_http_request(&config, "stream test");
    let mut transport = NativeHttpTransport::new(false).unwrap();
    let mut text = String::new();
    let response = transport
        .execute(
            &config,
            &request,
            false,
            &mut || Ok(None),
            Duration::from_secs(10),
            &mut || false,
            Some(&mut |part| {
                text.push_str(
                    part.pointer("/choices/0/delta/content")
                        .and_then(serde_json::Value::as_str)
                        .unwrap(),
                );
                observed_tx.send(()).unwrap();
            }),
        )
        .unwrap();
    server.join().unwrap();
    assert_eq!(text, "early");
    assert!(response.body.ends_with("data: [DONE]\n\n"));
}

#[test]
fn stream_failure_is_audited_without_response_body() {
    for (label, tail, expected) in [
        (
            "oversize",
            format!("data: {}", "x".repeat(4 * 1024 * 1024)),
            "model_stream_event_too_large",
        ),
        (
            "invalid",
            "data: private-response-marker\n\n".to_string(),
            "invalid_model_stream_event",
        ),
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let body = format!("data: {{\"choices\":[]}}\n\n{tail}");
        let server = thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            read_http_request(&mut socket);
            write!(socket, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nX-Request-Id: test-request-123\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).unwrap();
            if let Err(error) = socket.write_all(body.as_bytes()) {
                assert!(matches!(
                    error.kind(),
                    std::io::ErrorKind::BrokenPipe | std::io::ErrorKind::ConnectionReset
                ));
            }
        });
        let dir = std::env::temp_dir().join(crate::unique_id("stream_failure_audit"));
        std::fs::create_dir_all(&dir).unwrap();
        let audit_file = dir.join("api.jsonl");
        let config = local_config(addr, 10);
        let request = prepare_model_http_request(&config, label);
        let mut observer = |_: &serde_json::Value| {};
        let error = test_http_client()
            .execute_model_http_request(
                &config,
                &request,
                None,
                &audit_file,
                &mut || false,
                &mut Some(&mut observer),
            )
            .unwrap_err();
        server.join().unwrap();
        assert_eq!(error, expected);
        let audit = read_api_audit_doc(&api_audit_stream_path(&audit_file)).unwrap();
        let events = audit["events"].as_array().unwrap();
        let failure = events
            .iter()
            .find(|e| e["error_kind"] == "stream_decode_error")
            .unwrap();
        let request = events.iter().find(|e| e["type"] == "llm_request").unwrap();
        assert_eq!(failure["audit_request_id"], request["audit_request_id"]);
        assert_eq!(failure["status"], 200);
        assert_eq!(failure["transport"]["request_id"], "test-request-123");
        assert_eq!(failure["stream_diagnostics"]["event_count"], 1);
        assert_eq!(
            failure["stream_diagnostics"]["event_limit_bytes"],
            4 * 1024 * 1024
        );
        assert!(
            failure["stream_diagnostics"]["line_bytes"]
                .as_u64()
                .unwrap()
                + failure["stream_diagnostics"]["event_data_bytes"]
                    .as_u64()
                    .unwrap()
                > 0
        );
        assert_eq!(failure["body_omitted"], true);
        assert!(failure.get("body").is_none());
        assert!(!failure.to_string().contains("private-response-marker"));
        assert!(failure.to_string().len() < 2048);
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn unsupported_reasoning_is_rejected_before_transport_initialization() {
    let mut config = local_config("127.0.0.1:1".parse().unwrap(), 1);
    config.api_protocol = ApiProtocol::Anthropic;
    let mut request = prepare_model_http_request(&config, "hello");
    request.model_request.body = crate::model_api::build_model_request_with_policy(
        &config,
        &[],
        crate::model_api::StructuredOutputHint::None,
        &crate::reasoning::EffectiveReasoning::Enabled {
            intensity: Some("xhigh".into()),
        },
    );
    let mut client = test_http_client();
    let audit = test_audit_file("invalid-reasoning");
    let error = client
        .execute_prepared_request_with_cache_fallback(
            &config,
            request,
            None,
            &audit,
            &mut || false,
            None,
        )
        .unwrap_err();
    assert!(
        error.starts_with("unsupported_reasoning_intensity:"),
        "{error}"
    );
    assert!(client.transport.is_none());
    assert!(!audit.exists());
}

#[test]
fn responses_stream_failure_is_returned_and_audited_with_sanitized_details() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        read_http_request(&mut socket);
        let body = format!(
            "data: {}\n\n",
            serde_json::json!({
                "type": "response.failed",
                "response": {
                    "id": "resp_transport_123",
                    "status": "failed",
                    "error": {
                        "code": "server_error",
                        "type": "upstream_error",
                        "message": "provider failed sk-sensitive-token",
                    },
                    "metadata": {"private": "must-not-enter-audit"},
                },
            })
        );
        write!(
            socket,
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nX-Request-Id: upstream-request-456\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        )
        .unwrap();
    });
    let mut config = local_config(addr, 5);
    config.api_protocol = ApiProtocol::OpenAiResponses;
    config.openai_compatible.stream = true;
    let audit_file = test_audit_file("responses-failed-diagnostics");

    let error = call_model(&config, "trigger upstream failure", &audit_file).unwrap_err();
    assert!(
        error.starts_with("model_responses_stream_failed:"),
        "{error}"
    );
    assert!(error.contains("response_id=resp_transport_123"), "{error}");
    assert!(error.contains("code=server_error"), "{error}");
    assert!(
        error.contains("message=provider failed ***REDACTED***"),
        "{error}"
    );
    assert!(!error.contains("sk-sensitive-token"));
    server.join().unwrap();

    let stream_path = api_audit_stream_path(&audit_file);
    let document = read_api_audit_doc(&stream_path).unwrap();
    let response = document["events"]
        .as_array()
        .unwrap()
        .iter()
        .find(|event| event["type"] == "llm_response")
        .unwrap();
    assert_eq!(response["status"], 200);
    assert_eq!(response["error_kind"], "model_stream_error");
    assert_eq!(
        response["response"]["error"]["event_type"],
        "response.failed"
    );
    assert_eq!(response["response"]["error"]["code"], "server_error");
    assert_eq!(response["transport"]["request_id"], "upstream-request-456");
    let audit_text = response.to_string();
    assert!(audit_text.contains("***REDACTED***"));
    assert!(!audit_text.contains("sk-sensitive-token"));
    assert!(!audit_text.contains("must-not-enter-audit"));
    let _ = std::fs::remove_file(audit_file);
    let _ = std::fs::remove_file(stream_path);
}

#[test]
fn responses_provisional_content_arrives_before_terminal() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let (observed_tx, observed_rx) = std::sync::mpsc::channel();
    let first = "event: response.output_text.delta\ndata: {\"type\":\"response.output_text.delta\",\"delta\":\"early\"}\n\n";
    let last = "data: {\"type\":\"response.completed\",\"response\":{\"status\":\"completed\",\"output\":[{\"type\":\"message\",\"content\":[{\"type\":\"output_text\",\"text\":\"early\"}]}]}}\n\n";
    let server = thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        read_http_request(&mut socket);
        write!(socket, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", first.len() + last.len(), first).unwrap();
        socket.flush().unwrap();
        // A causal handshake, not a timing assertion: completion is withheld
        // until the transport observer has received the first content.
        observed_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        socket.write_all(last.as_bytes()).unwrap();
    });
    let mut config = local_config(addr, 10);
    config.api_protocol = ApiProtocol::OpenAiResponses;
    config.openai_compatible.stream = true;
    let request = prepare_model_http_request(&config, "stream test");
    let mut transport = NativeHttpTransport::new(false).unwrap();
    let mut text = String::new();
    let response = transport
        .execute(
            &config,
            &request,
            false,
            &mut || Ok(None),
            Duration::from_secs(10),
            &mut || false,
            Some(&mut |part| {
                if part["type"] != "response.output_text.delta" {
                    return;
                }
                text.push_str(
                    part.get("delta")
                        .and_then(serde_json::Value::as_str)
                        .unwrap(),
                );
                observed_tx.send(()).unwrap();
            }),
        )
        .unwrap();
    server.join().unwrap();
    assert_eq!(text, "early");
    assert_eq!(
        interpret_model_http_response(&config, 200, &response.body, "")
            .result
            .unwrap()
            .content,
        "early"
    );
}

#[test]
fn zhipu_native_stream_tool_roundtrip_over_real_http() {
    use crate::{
        ModelClient, NativeExchange, NativeToolChoice, NativeToolResult, ToolCallMode,
        ToolDefinition,
    };
    use serde_json::{json, Value};
    for suffix in ["5.2", "5.3", "5.3-flash"] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut cfg = local_config(listener.local_addr().unwrap(), 5);
        cfg.model = format!("glm-{suffix}");
        cfg.openai_compatible.catalog_id = Some(format!("z-glm{suffix}"));
        let server = thread::spawn(move || {
            for round in 0..2 {
                let (mut socket, _) = listener.accept().unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let raw = read_http_request(&mut socket);
                assert!(raw.starts_with("POST /v1/chat/completions "));
                let request: Value =
                    serde_json::from_str(raw.split_once("\r\n\r\n").unwrap().1).unwrap();
                assert_eq!(
                    request["thinking"],
                    json!({"type":"enabled","clear_thinking":true})
                );
                assert_eq!(request["reasoning_effort"], "max");
                assert_eq!(request["stream"], true);
                assert!(request.get("enable_thinking").is_none());
                assert!(request.get("stream_options").is_none());
                if round == 1 {
                    let messages = request["messages"].as_array().unwrap();
                    let index = messages
                        .iter()
                        .position(|m| m["role"] == "assistant")
                        .unwrap();
                    assert_eq!(messages[index]["reasoning_content"], "opaque-continuation");
                    assert_eq!(messages[index + 1]["tool_call_id"], "call_1");
                    assert_eq!(messages[index + 1]["content"], "fixture-result");
                }
                let event = if round == 0 {
                    json!({"choices":[{"delta":{"reasoning_content":"opaque-continuation","content":"working","tool_calls":[{"index":0,"id":"call_1","type":"function","function":{"name":"readfile","arguments":"{}"}}]},"finish_reason":"tool_calls"}]})
                } else {
                    json!({"choices":[{"delta":{"content":"finished"},"finish_reason":"stop"}]})
                };
                let body = format!("data: {event}\n\ndata: [DONE]\n\n");
                write!(socket,"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",body.len(),body).unwrap();
            }
        });
        let mut request = ModelInteractionRequest {
            rendered_prompt: "[BEGIN DELTA delta_id: pd_1, time_ms: 1]\n\n## USER\nread fixture"
                .into(),
            images: vec![],
            images_delta_id: None,
            supplement_image_groups: Vec::new(),
            static_tool_count: 1,
            tools: vec![ToolDefinition {
                name: "readfile".into(),
                description: "fixture tool".into(),
                input_schema: json!({"type":"object","properties":{}}),
            }],
            native_exchanges: vec![],
            resolved_mode: ToolCallMode::Native,
            parallel_tool_calls: false,
            send_parallel_tool_calls: true,
            tool_choice: NativeToolChoice::Auto,
            critical_reasoning: false,
            reasoning_adjust: 0,
            native_compaction_replays: Vec::new(),
        };
        let audit = test_audit_file("zhipu-roundtrip");
        let mut client = test_http_client();
        let first = client
            .call_model_interaction_streaming(&cfg, &request, &audit, &mut || false, &mut |_| {})
            .unwrap();
        assert_eq!(first.content, "working");
        request.native_exchanges.push(NativeExchange {
            delta_id: "pd_1".into(),
            assistant_text: first.content,
            calls: first.tool_calls,
            results: vec![NativeToolResult {
                call_id: "call_1".into(),
                name: "readfile".into(),
                content: "fixture-result".into(),
                is_error: false,
            }],
        });
        let last = client
            .call_model_interaction_streaming(&cfg, &request, &audit, &mut || false, &mut |_| {})
            .unwrap();
        assert_eq!(last.content, "finished");
        server.join().unwrap();
        let _ = std::fs::remove_file(audit);
    }
}

#[test]
fn non_stream_json_body_replays_reasoning_delta() {
    // Providers that ignore `stream: true` answer with one complete JSON body.
    // The reasoning must still reach the session capture (context replay and
    // the visible thinking chain) exactly as it does for SSE providers.
    let listener = match TcpListener::bind("127.0.0.1:0") {
        Ok(listener) => listener,
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => return,
        Err(error) => panic!("local test server bind failed: {error}"),
    };
    let addr = listener.local_addr().unwrap();
    let body = serde_json::json!({
        "choices": [{
            "message": {
                "content": "streamless answer",
                "reasoning_content": "NONSTREAM REASONING CHAIN"
            },
            "finish_reason": "stop"
        }],
        "usage": {"prompt_tokens": 1, "completion_tokens": 1, "total_tokens": 2}
    })
    .to_string();
    let body_len = body.len();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let _ = read_http_request(&mut stream);
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {body_len}\r\nConnection: close\r\n\r\n"
        )
        .unwrap();
        stream.write_all(body.as_bytes()).unwrap();
        stream.flush().unwrap();
    });

    let config = local_config(addr, 5);
    let audit_file = test_audit_file("nonstream-reasoning");
    let mut events = Vec::new();
    let request = crate::ModelInteractionRequest::inline("non-stream reasoning");
    let response = test_http_client().call_model_interaction_streaming(
        &config,
        &request,
        &audit_file,
        &mut || false,
        &mut |event: &serde_json::Value| events.push(event.clone()),
    );
    let response = response.unwrap();
    assert_eq!(response.content, "streamless answer");
    let replayed = events
        .iter()
        .find_map(|event| {
            event
                .pointer("/choices/0/delta/reasoning_content")
                .and_then(serde_json::Value::as_str)
        })
        .unwrap_or_else(|| {
            panic!("non-stream body must synthesize the reasoning delta: {events:?}")
        });
    assert_eq!(replayed, "NONSTREAM REASONING CHAIN");
    // Exactly one synthesized event: no fabricated content or duplicates.
    assert_eq!(events.len(), 1, "{events:?}");
    server.join().unwrap();
    let _ = std::fs::remove_file(audit_file);
}

#[test]
fn non_stream_json_body_without_reasoning_emits_no_reasoning_delta() {
    // Models without thinking must not fabricate an empty reasoning chain.
    let listener = match TcpListener::bind("127.0.0.1:0") {
        Ok(listener) => listener,
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => return,
        Err(error) => panic!("local test server bind failed: {error}"),
    };
    let addr = listener.local_addr().unwrap();
    let body = success_body("plain non-stream answer");
    let body_len = body.len();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let _ = read_http_request(&mut stream);
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {body_len}\r\nConnection: close\r\n\r\n"
        )
        .unwrap();
        stream.write_all(body.as_bytes()).unwrap();
        stream.flush().unwrap();
    });

    let config = local_config(addr, 5);
    let audit_file = test_audit_file("nonstream-no-reasoning");
    let mut events = Vec::new();
    let request = crate::ModelInteractionRequest::inline("non-stream no thinking");
    let response = test_http_client().call_model_interaction_streaming(
        &config,
        &request,
        &audit_file,
        &mut || false,
        &mut |event: &serde_json::Value| events.push(event.clone()),
    );
    let response = response.unwrap();
    assert_eq!(response.content, "plain non-stream answer");
    assert!(
        events.is_empty(),
        "reasoning-less bodies must synthesize nothing: {events:?}"
    );
    server.join().unwrap();
    let _ = std::fs::remove_file(audit_file);
}

#[test]
fn synthesized_reasoning_delta_supports_openai_and_anthropic_shapes() {
    let openai = crate::model_transport::synthesized_reasoning_delta(
        serde_json::json!({
            "choices": [{"message": {"content": "a", "reasoning_content": "R1"}}]
        })
        .to_string()
        .as_bytes(),
    )
    .expect("openai shape must synthesize");
    assert_eq!(
        openai.pointer("/choices/0/delta/reasoning_content"),
        Some(&serde_json::json!("R1"))
    );

    let anthropic = crate::model_transport::synthesized_reasoning_delta(
        serde_json::json!({
            "content": [
                {"type": "text", "text": "hi"},
                {"type": "thinking", "thinking": "THINK-A"},
                {"type": "thinking", "thinking": "THINK-B"}
            ]
        })
        .to_string()
        .as_bytes(),
    )
    .expect("anthropic shape must synthesize");
    assert_eq!(
        anthropic.get("type"),
        Some(&serde_json::json!("content_block_delta"))
    );
    assert_eq!(
        anthropic.pointer("/delta/type"),
        Some(&serde_json::json!("thinking_delta"))
    );
    assert_eq!(
        anthropic.pointer("/delta/thinking"),
        Some(&serde_json::json!("THINK-ATHINK-B"))
    );

    for body in [
        serde_json::json!({"choices": [{"message": {"content": "a", "reasoning_content": ""}}]})
            .to_string(),
        serde_json::json!({"choices": [{"message": {"content": "a"}}]}).to_string(),
        serde_json::json!({"content": [{"type": "text", "text": "no thinking"}]}).to_string(),
        "not json".to_string(),
    ] {
        assert!(
            crate::model_transport::synthesized_reasoning_delta(body.as_bytes()).is_none(),
            "must not synthesize without plaintext reasoning: {body}"
        );
    }
}

thread_local! {
    static REVOKE_ON_AUDIT: std::cell::Cell<Option<crate::ExternalRequestRevocation>> = const { std::cell::Cell::new(None) };
}
pub(super) fn after_prepare_audit() {
    if let Some(token) = REVOKE_ON_AUDIT.take() {
        token.revoke();
    }
}

fn guarded_fixture(listener: &TcpListener) -> (ModelServiceConfig, ModelInteractionRequest) {
    let mut config = LocalLLMKeyFile {
        api_key: "dummy".into(),
        available_models: vec!["test-model".into()],
    }
    .to_model_service_config("test-model");
    config.base_url = format!("http://{}/v1", listener.local_addr().unwrap());
    let mut request=ModelInteractionRequest::inline("[BEGIN SYSTEM PROMPT]\nSTATIC\n[END SYSTEM PROMPT]\n[BEGIN DELTA delta_id: pd_1, time_ms: 1]\n\n## USER\nlocal\n\n[BEGIN DELTA delta_id: pd_2, time_ms: 2]\n\n## RUNTIME\nexternal\n\n");
    request.images_delta_id = Some("pd_1".into());
    request
        .images
        .push(crate::ModelImagePart::new("image/png", "R1JFRU4="));
    request.supplement_image_groups.push((
        "pd_2".into(),
        vec![crate::ModelImagePart::new("image/png", "UkVE")],
    ));
    (config, request)
}

#[test]
fn controlled_post_rechecks_after_audit_before_submission() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let (config, request) = guarded_fixture(&listener);
    let audit = test_audit_file("recheck");
    let token = crate::ExternalRequestRevocation::new();
    REVOKE_ON_AUDIT.set(Some(token.clone()));
    let server = thread::spawn(move || {
        listener.set_nonblocking(true).unwrap();
        let start = Instant::now();
        let mut stream = loop {
            if let Ok((s, _)) = listener.accept() {
                break s;
            }
            assert!(start.elapsed() < Duration::from_secs(4));
            thread::sleep(Duration::from_millis(5));
        };
        stream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let wire = read_http_request(&mut stream);
        stream
            .write_all(&http_json_response(
                "200 OK",
                r#"{"choices":[{"message":{"content":"ok"},"finish_reason":"stop"}]}"#,
            ))
            .unwrap();
        wire
    });
    let response = test_http_client()
        .stream_checked(
            &config,
            &request,
            Some(&|_| !token.is_revoked()),
            &audit,
            &mut || false,
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(response.content, "ok");
    assert!(token.is_revoked());
    let wire = server.join().unwrap();
    let (headers, body) = wire.split_once("\r\n\r\n").unwrap();
    let headers = headers.to_ascii_lowercase();
    assert!(!headers.contains("transfer-encoding:"));
    assert_eq!(
        headers
            .lines()
            .filter(|l| l.starts_with("content-length:"))
            .collect::<Vec<_>>(),
        [format!("content-length: {}", body.len())]
    );
    assert!(body.contains("data:image/png;base64,R1JFRU4="));
    assert!(!body.contains("data:image/png;base64,UkVE"));
}

#[test]
fn controlled_post_audit_failure_never_connects() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let (config, request) = guarded_fixture(&listener);
    let blocker = test_audit_file("blocked");
    std::fs::write(&blocker, b"not a directory").unwrap();
    let result = test_http_client().stream_checked(
        &config,
        &request,
        Some(&|_| true),
        &blocker.join("audit.json"),
        &mut || false,
        &mut |_| {},
    );
    std::fs::remove_file(blocker).unwrap();
    assert_eq!(result.unwrap_err(), "model_audit_write_failed:request");
    listener.set_nonblocking(true).unwrap();
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}

#[test]
fn controlled_post_body_is_one_shot_only_for_guarded_requests() {
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let url = Url::parse("http://127.0.0.1:9/").unwrap();
    for controlled in [false, true] {
        let builder = post_builder(
            &client,
            url.clone(),
            HeaderMap::new(),
            b"{}".to_vec(),
            controlled,
        );
        assert_eq!(builder.try_clone().is_none(), controlled);
        let request = builder.build().unwrap();
        assert_eq!(request.try_clone().is_none(), controlled);
        if controlled {
            assert_eq!(request.headers()[reqwest::header::CONTENT_LENGTH], "2");
        }
    }
}
