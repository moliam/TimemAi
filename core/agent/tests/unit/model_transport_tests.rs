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
fn transport_failure_is_audited_with_the_request_id() {
    // A transport failure never produces an HTTP response, so before this
    // fix it left no audit record at all: only the retry loop wrote
    // `model_retry`, and a request that never returned never reached it.
    // Pair the failure with its request by id and keep the endpoint URL out.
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
    let audit_file = test_audit_file("failure-audit");
    let error = call_model(&config, "failure-audit", &audit_file).unwrap_err();
    assert_eq!(
        error,
        "model_timeout: stage=response_body no progress for 1 seconds"
    );
    server.join().unwrap();
    let audit = read_api_audit_doc(&api_audit_stream_path(&audit_file)).unwrap();
    let events = audit["events"].as_array().unwrap();
    let request = events
        .iter()
        .find(|e| e["type"] == "llm_request")
        .expect("request audited");
    let failure = events
        .iter()
        .find(|e| e["type"] == "llm_error")
        .expect("transport failure audited");
    assert_eq!(failure["audit_request_id"], request["audit_request_id"]);
    assert_eq!(failure["error_kind"], "timeout");
    assert_eq!(failure["error"], "model_timeout");
    assert_eq!(failure["timeout_secs"], 1);
    assert!(failure["elapsed_ms"].as_u64().unwrap() >= 1000);
    // The reqwest detail carries the endpoint URL; it must not be persisted.
    let failure_text = failure.to_string();
    assert!(!failure_text.contains(&addr.to_string()), "{failure_text}");
    assert!(!failure_text.contains("http://"), "{failure_text}");
    let _ = std::fs::remove_file(audit_file);
}

/// Test-only pause point of the watchdog thread between "fired" and the
/// audit write, so tests can move the owner (execute) and the audit path
/// while the diagnosis is in flight. Process-wide because the watchdog runs
/// on its own thread; one test uses it at a time.
static WATCHDOG_FIRED_HOOK: std::sync::Mutex<Option<(String, Box<dyn FnOnce() + Send>)>> =
    std::sync::Mutex::new(None);
static WATCHDOG_DIAGNOSTICS: std::sync::Mutex<Vec<crate::ModelWatchdogReport>> =
    std::sync::Mutex::new(Vec::new());

pub(super) fn watchdog_fired(audit_request_id: &str) {
    // Keyed by request id so a watchdog left behind by an earlier test can
    // never consume another test's hook.
    let hook = WATCHDOG_FIRED_HOOK
        .lock()
        .ok()
        .and_then(|mut hook| match hook.as_mut() {
            Some((id, _)) if id == audit_request_id => hook.take().map(|(_, hook)| hook),
            _ => None,
        });
    if let Some(hook) = hook {
        hook();
    }
}

/// Test-only pause point *after* the watchdog won the arbitration and
/// *before* it poisons the client: lets a test move the owner through its
/// `Fired` observation and into a later `execute` while the latch is still
/// open. Keyed by request id like `WATCHDOG_FIRED_HOOK`.
static WATCHDOG_WON_HOOK: std::sync::Mutex<Option<(String, Box<dyn FnOnce() + Send>)>> =
    std::sync::Mutex::new(None);

pub(super) fn watchdog_won(audit_request_id: &str) {
    let hook = WATCHDOG_WON_HOOK
        .lock()
        .ok()
        .and_then(|mut hook| match hook.as_mut() {
            Some((id, _)) if id == audit_request_id => hook.take().map(|(_, hook)| hook),
            _ => None,
        });
    if let Some(hook) = hook {
        hook();
    }
}

/// Test-only record that a watchdog reached its fire point but lost the
/// arbitration to the owner (the request had already completed).
static WATCHDOG_LOST_ARBITRATIONS: std::sync::Mutex<Vec<String>> =
    std::sync::Mutex::new(Vec::new());

pub(super) fn watchdog_lost_arbitration(audit_request_id: &str) {
    if let Ok(mut lost) = WATCHDOG_LOST_ARBITRATIONS.lock() {
        lost.push(audit_request_id.to_string());
    }
}

fn watchdog_lost_arbitration_for(audit_request_id: &str) -> bool {
    WATCHDOG_LOST_ARBITRATIONS
        .lock()
        .map(|lost| lost.iter().any(|id| id == audit_request_id))
        .unwrap_or(false)
}

pub(super) fn watchdog_diagnostic(report: &crate::ModelWatchdogReport) {
    if let Ok(mut records) = WATCHDOG_DIAGNOSTICS.lock() {
        records.push(report.clone());
    }
}

/// Blocks until the watchdog thread for `audit_request_id` has emitted its
/// stderr diagnosis (which happens right after `fired` is latched).
fn take_watchdog_diagnostic(audit_request_id: &str) -> crate::ModelWatchdogReport {
    let started = Instant::now();
    loop {
        if let Ok(mut records) = WATCHDOG_DIAGNOSTICS.lock() {
            if let Some(index) = records
                .iter()
                .position(|report| report.audit_request_id == audit_request_id)
            {
                return records.remove(index);
            }
        }
        // The watchdog fires at inactivity + grace (11s with a 1s timeout),
        // so wait well past that.
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "watchdog diagnostic for {audit_request_id} never arrived"
        );
        thread::sleep(Duration::from_millis(10));
    }
}

/// Installs a sink on the calling thread (the thread that will run
/// `execute`) and returns a handle to the collected reports.
fn install_thread_watchdog_sink(
    collected: &std::sync::Arc<std::sync::Mutex<Vec<crate::ModelWatchdogReport>>>,
) {
    let target = std::sync::Arc::clone(collected);
    crate::set_thread_model_watchdog_sink(Some(std::sync::Arc::new(move |report| {
        target.lock().unwrap().push(report);
    })));
}

fn watchdog_report_collector() -> std::sync::Arc<std::sync::Mutex<Vec<crate::ModelWatchdogReport>>>
{
    std::sync::Arc::new(std::sync::Mutex::new(Vec::new()))
}

// macOS inherits O_NONBLOCK from the listener. Poll accept with a deadline,
// then use bounded blocking I/O even if the client has not sent its bytes yet.
fn blocking_fixture_stream(stream: &std::net::TcpStream, timeout: Duration) {
    stream.set_nonblocking(false).unwrap();
    stream.set_read_timeout(Some(timeout)).unwrap();
    stream.set_write_timeout(Some(timeout)).unwrap();
}

fn accept_watchdog_request(listener: &TcpListener) -> std::net::TcpStream {
    listener.set_nonblocking(true).unwrap();
    let start = Instant::now();
    loop {
        match listener.accept() {
            Ok((stream, _)) => {
                blocking_fixture_stream(&stream, Duration::from_secs(3));
                return stream;
            }
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                assert!(start.elapsed() < Duration::from_secs(5), "no connection");
                thread::sleep(Duration::from_millis(5));
            }
            Err(error) => panic!("watchdog fixture accept failed: {error}"),
        }
    }
}

/// Simulates the production wedge: the transport thread is stuck inside a
/// synchronous callback (not parked), so the inactivity timer inside
/// `block_on` is never polled and the request never returns on its own.
/// The watchdog must fire, name the stage it saw, record kernel thread
/// state (bounded, with the transport row kept), hand a typed report to
/// the thread's sink, and poison the client so the *next* request fails
/// fast instead of wedging a second time.
#[test]
fn watchdog_reports_a_wedged_callback_and_poisons_the_next_execute() {
    let listener = match TcpListener::bind("127.0.0.1:0") {
        Ok(listener) => listener,
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => return,
        Err(error) => panic!("local test server bind failed: {error}"),
    };
    let addr = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        let mut stream = accept_watchdog_request(&listener);
        let _ = read_http_request(&mut stream);
        // Answer normally; the wedge is on our side, inside should_cancel.
        let body = success_body("late");
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        )
        .unwrap();
        stream.flush().unwrap();
    });
    // More threads than `thread_states` may hold, so the cap is exercised
    // and the transport row must still survive it. Only Linux reads /proc.
    #[cfg(target_os = "linux")]
    let crowd = {
        let release = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let mut joins = Vec::new();
        for _ in 0..80 {
            let release = std::sync::Arc::clone(&release);
            joins.push(thread::spawn(move || {
                while !release.load(std::sync::atomic::Ordering::Relaxed) {
                    thread::sleep(Duration::from_millis(20));
                }
            }));
        }
        (release, joins)
    };
    let config = local_config(addr, 1);
    let audit_file = test_audit_file("watchdog-wedge");
    let mut client = test_http_client();
    let wedge_for = Duration::from_secs(1) + WATCHDOG_GRACE + Duration::from_millis(1500);
    let reports = watchdog_report_collector();
    install_thread_watchdog_sink(&reports);
    let mut polls = 0u32;
    let first = client.call_model(&config, "wedge", &audit_file, &mut || {
        polls += 1;
        if polls == 1 {
            // Let the first select! poll the request future so the server
            // sees the connection; the wedge starts on the next tick.
            return false;
        }
        // Block the transport thread past the watchdog deadline, then
        // report cancel so the call unwinds once the block ends.
        thread::sleep(wedge_for);
        true
    });
    server.join().unwrap();
    // The wedge is reported as a timeout of *this* call, not as the cancel
    // the stub eventually returned; the audit record is written by the
    // owner thread before the call returns.
    assert_eq!(first.unwrap_err(), "model_timeout: stage=watchdog");
    #[cfg(target_os = "linux")]
    {
        crowd.0.store(true, std::sync::atomic::Ordering::Relaxed);
        for join in crowd.1 {
            join.join().unwrap();
        }
    }
    crate::set_thread_model_watchdog_sink(None);

    let audit = read_api_audit_doc(&api_audit_stream_path(&audit_file)).unwrap();
    let events = audit["events"].as_array().unwrap();
    let request = events
        .iter()
        .find(|e| e["type"] == "llm_request")
        .expect("request audited");
    let watchdog = events
        .iter()
        .find(|e| e["type"] == "model_watchdog")
        .expect("watchdog audit event");
    assert_eq!(watchdog["audit_request_id"], request["audit_request_id"]);
    assert_eq!(watchdog["stage"], "should_cancel", "{watchdog}");
    assert_eq!(watchdog["timeout_secs"], 1);
    assert_eq!(
        watchdog["inactivity_budget_ms"],
        (Duration::from_secs(1) + WATCHDOG_GRACE).as_millis() as u64
    );
    assert!(watchdog["elapsed_ms"].as_u64().unwrap() >= 1_000);
    assert!(watchdog["time_ms"].as_i64().unwrap() > 0);
    // The owner paired its own failure with the same request.
    let failure = events
        .iter()
        .find(|e| e["type"] == "llm_error")
        .expect("owner audited the watchdog timeout");
    assert_eq!(failure["audit_request_id"], request["audit_request_id"]);
    assert_eq!(failure["error"], "model_timeout");
    let watchdog_text = watchdog.to_string();
    assert!(
        !watchdog_text.contains(&addr.to_string()),
        "{watchdog_text}"
    );
    // The typed report reaches the thread's sink with the same facts as the
    // audit event, paired with the request that was dispatched.
    let report = reports
        .lock()
        .unwrap()
        .first()
        .cloned()
        .expect("sink report");
    assert_eq!(report.stage, "should_cancel");
    assert_eq!(report.timeout_secs, 1);
    assert_eq!(
        report.audit_request_id,
        request["audit_request_id"].as_str().unwrap()
    );
    assert!(report.elapsed_ms >= 1_000);
    assert_eq!(
        report.thread_states_truncated,
        watchdog["thread_states_truncated"] == true
    );
    assert_eq!(
        report.thread_states.len(),
        watchdog["thread_states"].as_array().unwrap().len()
    );

    #[cfg(target_os = "linux")]
    {
        // Kernel thread facts exist only on Linux. The transport row must be
        // flagged so a reader can tell which thread wedged without guessing;
        // its wait name is whatever the wedge is in (here a nanosleep), so
        // the assertion is about attribution, not about a specific wchan.
        let transport_tid = watchdog["transport_tid"].as_u64().expect("transport tid");
        let states = watchdog["thread_states"].as_array().expect("thread states");
        assert!(states.len() <= 64, "thread_states cap: {}", states.len());
        assert_eq!(watchdog["thread_states_truncated"], true);
        let transport_row = states
            .iter()
            .find(|state| state["is_transport_thread"] == true)
            .unwrap_or_else(|| panic!("transport thread row missing: {states:?}"));
        assert_eq!(transport_row["tid"], transport_tid.to_string());
        assert!(!transport_row["wchan"].as_str().unwrap().is_empty());
        let transport = report.transport_tid.expect("report transport tid");
        assert_eq!(
            Some(transport),
            report
                .thread_states
                .iter()
                .find(|row| row["is_transport_thread"] == true)
                .and_then(|row| row["tid"].as_str())
                .and_then(|tid| tid.parse::<u64>().ok())
        );
    }

    // Poisoned: the next execute fails before touching the network.
    let second = client.call_model(&config, "poisoned", &audit_file, &mut || false);
    assert_eq!(
        second.unwrap_err(),
        "model_timeout: stage=transport_poisoned"
    );
    let audit = read_api_audit_doc(&api_audit_stream_path(&audit_file)).unwrap();
    let events = audit["events"].as_array().unwrap();
    let poisoned = events
        .iter()
        .rfind(|e| e["type"] == "llm_error")
        .expect("poisoned failure audited");
    assert_eq!(poisoned["error_kind"], "timeout");
    assert_eq!(poisoned["error"], "model_timeout");
    let _ = std::fs::remove_file(audit_file);
}

/// The watchdog measures *inactivity*, never total duration: a stream that
/// keeps delivering content well past `inactivity + grace` must complete
/// normally, leave no `model_watchdog` event, and leave the client usable.
/// This is the regression for the v1 watchdog that poisoned any request
/// longer than its budget.
#[test]
fn watchdog_stays_quiet_for_a_progressing_stream_and_does_not_poison() {
    let listener = match TcpListener::bind("127.0.0.1:0") {
        Ok(listener) => listener,
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => return,
        Err(error) => panic!("local test server bind failed: {error}"),
    };
    let addr = listener.local_addr().unwrap();
    let chunks = 30u32;
    let interval_ms = 400u64;
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let _ = read_http_request(&mut stream);
        stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n").unwrap();
        let chunk = |stream: &mut std::net::TcpStream, data: &str| {
            write!(stream, "{:x}\r\n{}\r\n", data.len(), data).unwrap();
            stream.flush().unwrap();
        };
        for _ in 0..chunks {
            chunk(
                &mut stream,
                "data: {\"choices\":[{\"delta\":{\"content\":\"x\"}}]}\n\n",
            );
            thread::sleep(Duration::from_millis(interval_ms));
        }
        chunk(
            &mut stream,
            "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n",
        );
        stream.write_all(b"0\r\n\r\n").unwrap();
        listener.set_nonblocking(true).unwrap();
        let started = Instant::now();
        while started.elapsed() < Duration::from_secs(2) {
            if let Ok((mut next, _)) = listener.accept() {
                blocking_fixture_stream(&next, Duration::from_secs(3));
                let _ = read_http_request(&mut next);
                next.write_all(&http_json_response("200 OK", &success_body("second")))
                    .unwrap();
                return true;
            }
            thread::sleep(Duration::from_millis(10));
        }
        false
    });
    let config = local_config(addr, 1);
    let audit_file = test_audit_file("watchdog-progressing");
    let mut client = test_http_client();
    let reports = watchdog_report_collector();
    install_thread_watchdog_sink(&reports);
    let started = Instant::now();
    let first = client
        .call_model(&config, "stream", &audit_file, &mut || false)
        .unwrap();
    let elapsed = started.elapsed();
    // The stream ran longer than the whole watchdog budget, so the watchdog
    // had every chance to misfire had it measured total duration.
    assert!(
        elapsed > Duration::from_secs(1) + WATCHDOG_GRACE,
        "{elapsed:?}"
    );
    assert_eq!(first.content, "x".repeat(chunks as usize));
    let second = client
        .call_model(&config, "second", &audit_file, &mut || false)
        .map(|response| response.content);
    let second_reached_wire = server.join().unwrap();
    crate::set_thread_model_watchdog_sink(None);
    let audit = read_api_audit_doc(&api_audit_stream_path(&audit_file)).unwrap();
    let events = audit["events"].as_array().unwrap();
    let watchdog_events = events
        .iter()
        .filter(|e| e["type"] == "model_watchdog")
        .count();
    assert_eq!(watchdog_events, 0, "{events:?}");
    assert!(reports.lock().unwrap().is_empty());
    assert_eq!(second, Ok("second".to_string()));
    assert!(second_reached_wire, "second request never reached the wire");
    let _ = std::fs::remove_file(audit_file);
}

/// The healthy path must not trip the watchdog: a request that answers
/// well inside its budget leaves no `model_watchdog` event and does not
/// poison the client.
#[test]
fn watchdog_stays_quiet_for_a_healthy_request() {
    let listener = match TcpListener::bind("127.0.0.1:0") {
        Ok(listener) => listener,
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => return,
        Err(error) => panic!("local test server bind failed: {error}"),
    };
    let addr = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let _ = read_http_request(&mut stream);
        let body = success_body("ok");
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        )
        .unwrap();
        stream.flush().unwrap();
    });
    let config = local_config(addr, 30);
    let audit_file = test_audit_file("watchdog-quiet");
    let mut client = test_http_client();
    let response = client
        .call_model(&config, "healthy", &audit_file, &mut || false)
        .unwrap();
    server.join().unwrap();
    assert_eq!(response.content, "ok");
    let audit = read_api_audit_doc(&api_audit_stream_path(&audit_file)).unwrap();
    let events = audit["events"].as_array().unwrap();
    assert!(
        !events.iter().any(|e| e["type"] == "model_watchdog"),
        "{events:?}"
    );
    let _ = std::fs::remove_file(audit_file);
}

/// Audit ownership: the watchdog thread never writes the audit file. While
/// the owner (`execute`) is still wedged the record is absent; when the
/// owner returns it writes the record itself on its own thread, paired with
/// its request, and ends the call as a timeout. A detached diagnostic
/// thread therefore can never outlive the execute epoch and the mem space
/// that owned the audit path.
#[test]
fn watchdog_thread_never_writes_the_audit_and_the_owner_writes_it_on_return() {
    let listener = match TcpListener::bind("127.0.0.1:0") {
        Ok(listener) => listener,
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => return,
        Err(error) => panic!("local test server bind failed: {error}"),
    };
    let addr = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        let mut stream = accept_watchdog_request(&listener);
        let _ = read_http_request(&mut stream);
        let body = success_body("late");
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        )
        .unwrap();
        stream.flush().unwrap();
    });
    let config = local_config(addr, 1);
    let audit_file = test_audit_file("watchdog-owner-writes");
    let audit_stream = api_audit_stream_path(&audit_file);
    let mut client = test_http_client();
    let reports = watchdog_report_collector();
    let (fired_tx, fired_rx) = std::sync::mpsc::channel();
    let (resume_tx, resume_rx) = std::sync::mpsc::channel();
    let release = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let wedge_release = std::sync::Arc::clone(&release);
    let transport = {
        let config = config.clone();
        let audit_file = audit_file.clone();
        let reports = std::sync::Arc::clone(&reports);
        thread::spawn(move || {
            // The sink is per thread and `execute` runs here.
            install_thread_watchdog_sink(&reports);
            let mut polls = 0u32;
            client.call_model(&config, "wedge", &audit_file, &mut || {
                polls += 1;
                if polls == 1 {
                    return false;
                }
                let started = Instant::now();
                while !wedge_release.load(std::sync::atomic::Ordering::Relaxed) {
                    assert!(
                        started.elapsed() < Duration::from_secs(20),
                        "owner never released"
                    );
                    thread::sleep(Duration::from_millis(10));
                }
                true
            })
        })
    };
    // The request id is on the wire before the wedge; arm the pause hook
    // for exactly this request, then wait for the watchdog to reach it.
    let started = Instant::now();
    let request_id = loop {
        if let Ok(doc) = read_api_audit_doc(&audit_stream) {
            if let Some(id) = doc["events"]
                .as_array()
                .and_then(|events| events.iter().find(|e| e["type"] == "llm_request"))
                .and_then(|e| e["audit_request_id"].as_str())
            {
                break id.to_string();
            }
        }
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "request not audited"
        );
        thread::sleep(Duration::from_millis(10));
    };
    *WATCHDOG_FIRED_HOOK.lock().unwrap() = Some((
        request_id.clone(),
        Box::new(move || {
            fired_tx.send(()).unwrap();
            resume_rx.recv_timeout(Duration::from_secs(20)).unwrap();
        }),
    ));
    // The watchdog has fired and is paused before its stderr/sink output;
    // the owner is still wedged and nothing has reached the audit yet.
    fired_rx.recv_timeout(Duration::from_secs(30)).unwrap();
    let events_before = read_api_audit_doc(&audit_stream).unwrap()["events"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    assert!(
        !events_before.iter().any(|e| e["type"] == "model_watchdog"),
        "{events_before:?}"
    );
    resume_tx.send(()).unwrap();
    let report = take_watchdog_diagnostic(&request_id);
    let events_still = read_api_audit_doc(&audit_stream).unwrap()["events"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    assert!(
        !events_still.iter().any(|e| e["type"] == "model_watchdog"),
        "watchdog thread wrote the audit while the owner was wedged: {events_still:?}"
    );
    let sunk = reports.lock().unwrap().clone();
    assert_eq!(sunk, vec![report.clone()]);
    assert_eq!(report.stage, "should_cancel");
    assert_eq!(report.audit_request_id, request_id);
    assert!(report.elapsed_ms >= 1_000);
    assert_eq!(report.timeout_secs, 1);
    // The owner unwinds: it writes the record itself, paired with its own
    // request, and ends the call as a timeout.
    release.store(true, std::sync::atomic::Ordering::Relaxed);
    assert_eq!(
        transport.join().unwrap().unwrap_err(),
        "model_timeout: stage=watchdog"
    );
    server.join().unwrap();
    let events = read_api_audit_doc(&audit_stream).unwrap()["events"]
        .as_array()
        .unwrap()
        .clone();
    let watchdog = events
        .iter()
        .find(|e| e["type"] == "model_watchdog")
        .expect("owner wrote the watchdog record");
    assert_eq!(watchdog["audit_request_id"], request_id);
    assert_eq!(watchdog["stage"], "should_cancel");
    let failure = events
        .iter()
        .find(|e| e["type"] == "llm_error")
        .expect("owner audited the failure");
    assert_eq!(failure["audit_request_id"], request_id);
    assert_eq!(failure["error"], "model_timeout");
    let _ = std::fs::remove_file(&audit_stream);
    let _ = std::fs::remove_file(&audit_file);
}

/// The watchdog's diagnosis (stderr + session sink) must not depend on the
/// audit lock: with another writer holding the space's audit lock the
/// watchdog still reports on time, and only the owner's own audit write
/// waits for the lock like any other writer.
#[test]
fn watchdog_diagnostic_does_not_wait_for_the_audit_lock() {
    let listener = match TcpListener::bind("127.0.0.1:0") {
        Ok(listener) => listener,
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => return,
        Err(error) => panic!("local test server bind failed: {error}"),
    };
    let addr = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        let mut stream = accept_watchdog_request(&listener);
        let _ = read_http_request(&mut stream);
        let body = success_body("late");
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        )
        .unwrap();
        stream.flush().unwrap();
    });
    let config = local_config(addr, 1);
    let audit_file = test_audit_file("watchdog-busy-lock");
    let audit_stream = api_audit_stream_path(&audit_file);
    let mut client = test_http_client();
    let reports = watchdog_report_collector();
    let wedge_for = Duration::from_secs(1) + WATCHDOG_GRACE + Duration::from_millis(1500);
    let transport = {
        let config = config.clone();
        let audit_file = audit_file.clone();
        let reports = std::sync::Arc::clone(&reports);
        thread::spawn(move || {
            install_thread_watchdog_sink(&reports);
            let mut polls = 0u32;
            client.call_model(&config, "wedge", &audit_file, &mut || {
                polls += 1;
                if polls == 1 {
                    return false;
                }
                thread::sleep(wedge_for);
                true
            })
        })
    };
    // The request is on the wire before the lock is taken, so the holder
    // stands in for a writer that started after the request wedged.
    let started = Instant::now();
    let request_id = loop {
        if let Ok(doc) = read_api_audit_doc(&audit_stream) {
            if let Some(id) = doc["events"]
                .as_array()
                .and_then(|events| events.iter().find(|e| e["type"] == "llm_request"))
                .and_then(|e| e["audit_request_id"].as_str())
            {
                break id.to_string();
            }
        }
        assert!(started.elapsed() < Duration::from_secs(5));
        thread::sleep(Duration::from_millis(10));
    };
    let guard = crate::MemGuard::for_audit_file(&audit_file);
    let (unlock_tx, unlock_rx) = std::sync::mpsc::channel::<()>();
    let (locked_tx, locked_rx) = std::sync::mpsc::channel::<()>();
    // The holder signals from inside the lock, so "the lock is taken" is a
    // fact the test observes rather than a timing guess.
    let holder = thread::spawn(move || {
        guard.with_write(|| {
            let _ = locked_tx.send(());
            unlock_rx.recv()
        })
    });
    locked_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("holder took the audit lock");
    // A plain blocking write that must wait behind the holder: it cannot
    // finish while the holder keeps the lock.
    let probe = {
        let audit_file = audit_file.clone();
        thread::spawn(move || {
            crate::append_audit_event(&audit_file, &serde_json::json!({"type": "probe"}))
        })
    };
    // Diagnosis arrives while the lock is held and the owner is wedged.
    let report = take_watchdog_diagnostic(&request_id);
    assert_eq!(report.audit_request_id, request_id);
    let sunk = reports.lock().unwrap().clone();
    assert_eq!(sunk, vec![report.clone()]);
    assert!(
        !probe.is_finished(),
        "audit lock was not held for the whole wedge"
    );
    // Release: the probe write completes, then the owner unwinds and writes
    // its own record (waiting for the lock like any other writer).
    unlock_tx.send(()).unwrap();
    let _ = holder.join().unwrap();
    let _ = probe.join().unwrap();
    assert_eq!(
        transport.join().unwrap().unwrap_err(),
        "model_timeout: stage=watchdog"
    );
    server.join().unwrap();
    let events = read_api_audit_doc(&audit_stream).unwrap()["events"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let watchdog = events
        .iter()
        .find(|e| e["type"] == "model_watchdog")
        .expect("owner wrote the watchdog record");
    assert_eq!(watchdog["audit_request_id"], request_id);
    let _ = std::fs::remove_file(&audit_stream);
    let _ = std::fs::remove_file(&audit_file);
}

#[test]
fn delayed_watchdog_of_a_completed_request_cannot_touch_the_next_request() {
    let listener = match TcpListener::bind("127.0.0.1:0") {
        Ok(listener) => listener,
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => return,
        Err(error) => panic!("local test server bind failed: {error}"),
    };
    let addr = listener.local_addr().unwrap();
    let wait = Duration::from_secs(6);
    let (second_wire_tx, second_wire_rx) = std::sync::mpsc::channel();
    let (second_send_tx, second_send_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
    let (first_done_tx, first_done_rx) = std::sync::mpsc::channel();
    let (sampled_tx, sampled_rx) = std::sync::mpsc::channel();
    let (fire_tx, fire_rx) = std::sync::mpsc::channel();
    let server = thread::spawn(move || {
        let (mut first, _) = listener.accept().unwrap();
        first.set_read_timeout(Some(wait)).unwrap();
        assert!(read_http_request(&mut first).contains("owner-one"));
        let _ = first.write_all(&http_json_response("200 OK", &success_body("first")));
        drop(first);
        let (mut second, _) = listener.accept().unwrap();
        second.set_read_timeout(Some(wait)).unwrap();
        assert!(read_http_request(&mut second).contains("owner-two"));
        second_wire_tx.send(()).unwrap();
        let _ = second_send_rx.recv_timeout(wait);
        // The fixed request must reach the fake model's answer.
        let _ = second.write_all(&http_json_response("200 OK", &success_body("second")));
    });
    let config = local_config(addr, 1);
    let first_audit = test_audit_file("delayed-watchdog-one");
    let second_audit = test_audit_file("delayed-watchdog-two");
    let first_stream = api_audit_stream_path(&first_audit);
    let second_stream = api_audit_stream_path(&second_audit);
    let reports = watchdog_report_collector();
    let owner = {
        let config = config.clone();
        let reports = std::sync::Arc::clone(&reports);
        let first_audit = first_audit.clone();
        let second_audit = second_audit.clone();
        thread::spawn(move || {
            install_thread_watchdog_sink(&reports);
            let mut client = test_http_client();
            let mut polls = 0u32;
            let first = client.call_model(&config, "owner-one", &first_audit, &mut || {
                polls += 1;
                if polls == 2 {
                    // Hold the transport thread past the watchdog budget;
                    // the test releases it once request two is on the wire.
                    release_rx.recv_timeout(Duration::from_secs(20)).unwrap();
                    return true;
                }
                false
            });
            first_done_tx
                .send(first.map(|response| response.content))
                .unwrap();
            let mut config = config;
            config.timeout_secs = 5;
            client
                .call_model(&config, "owner-two", &second_audit, &mut || false)
                .map(|response| response.content)
        })
    };
    // Arm the pause hook for request one before its watchdog fires, and
    // wait until that watchdog has sampled and is about to fire.
    let started = Instant::now();
    let old_id = loop {
        if let Ok(doc) = read_api_audit_doc(&first_stream) {
            if let Some(id) = doc["events"]
                .as_array()
                .and_then(|events| events.iter().find(|e| e["type"] == "llm_request"))
                .and_then(|e| e["audit_request_id"].as_str())
            {
                break id.to_string();
            }
        }
        assert!(started.elapsed() < wait, "first request not audited");
        thread::sleep(Duration::from_millis(5));
    };
    *WATCHDOG_FIRED_HOOK.lock().unwrap() = Some((
        old_id.clone(),
        Box::new(move || {
            sampled_tx.send(()).unwrap();
            fire_rx.recv_timeout(wait).unwrap();
        }),
    ));
    sampled_rx.recv_timeout(Duration::from_secs(15)).unwrap();
    // Request one completes while its watchdog is paused before firing.
    release_tx.send(()).unwrap();
    let first = first_done_rx.recv_timeout(wait).unwrap();
    assert_eq!(first, Err("cancelled_by_user".to_string()));
    // Request two is on the wire before the old watchdog is let go.
    second_wire_rx.recv_timeout(wait).unwrap();
    fire_tx.send(()).unwrap();
    second_send_tx.send(()).unwrap();
    let second = owner.join().unwrap();
    server.join().unwrap();
    crate::set_thread_model_watchdog_sink(None);
    let second_events = read_api_audit_doc(&second_stream).unwrap()["events"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let foreign_watchdog = second_events.iter().any(|e| {
        e["type"] == "model_watchdog" && e["audit_request_id"].as_str() == Some(old_id.as_str())
    });
    assert_eq!(
        second,
        Ok("second".to_string()),
        "second request must succeed"
    );
    assert!(
        !foreign_watchdog,
        "old watchdog leaked into the second audit: {second_events:?}"
    );
    assert!(
        !second_events.iter().any(|e| e["type"] == "model_watchdog"),
        "{second_events:?}"
    );
    // The late observer lost the arbitration and published nothing.
    assert!(
        watchdog_lost_arbitration_for(&old_id),
        "old watchdog must have lost the arbitration"
    );
    assert!(
        reports.lock().unwrap().is_empty(),
        "no sink report for a completed request"
    );
    let _ = std::fs::remove_file(&first_stream);
    let _ = std::fs::remove_file(&first_audit);
    let _ = std::fs::remove_file(&second_stream);
    let _ = std::fs::remove_file(&second_audit);
}

/// The opposite arbitration from the test above: the watchdog *wins* while
/// the owner is still stuck, then pauses between `Fired` and the client
/// poison. The owner observes `Fired`, writes its own audit and returns a
/// timeout; the very next `execute` on the same client must be refused
/// before any network request, even though the watchdog has not latched yet.
/// The owner latches the poison itself on the `Fired` path.
#[test]
fn a_winning_watchdog_poisons_the_client_before_the_owner_lets_the_next_request_out() {
    let listener = match TcpListener::bind("127.0.0.1:0") {
        Ok(listener) => listener,
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => return,
        Err(error) => panic!("local test server bind failed: {error}"),
    };
    let addr = listener.local_addr().unwrap();
    let wait = Duration::from_secs(6);
    let (second_wire_tx, second_wire_rx) = std::sync::mpsc::channel();
    let (second_send_tx, second_send_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
    let (first_done_tx, first_done_rx) = std::sync::mpsc::channel();
    let (won_tx, won_rx) = std::sync::mpsc::channel();
    let (latch_tx, latch_rx) = std::sync::mpsc::channel();
    let server = thread::spawn(move || {
        let (mut first, _) = listener.accept().unwrap();
        first.set_read_timeout(Some(wait)).unwrap();
        assert!(read_http_request(&mut first).contains("owner-one"));
        let _ = first.write_all(&http_json_response("200 OK", &success_body("first")));
        drop(first);
        // A second connection is a test failure, but the server must answer
        // it so the owner thread can finish and report. With the fix in
        // place no second connection ever arrives, so the accept is bounded
        // and the thread always exits instead of leaking behind the test.
        listener.set_nonblocking(true).unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        let second = loop {
            match listener.accept() {
                Ok((stream, _)) => break Some(stream),
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    if Instant::now() >= deadline {
                        break None;
                    }
                    thread::sleep(Duration::from_millis(20));
                }
                Err(error) => panic!("second accept failed: {error}"),
            }
        };
        let Some(mut second) = second else {
            return;
        };
        blocking_fixture_stream(&second, wait);
        assert!(read_http_request(&mut second).contains("owner-two"));
        second_wire_tx.send(()).unwrap();
        let _ = second_send_rx.recv_timeout(wait);
        let _ = second.write_all(&http_json_response("200 OK", &success_body("second")));
    });
    let config = local_config(addr, 1);
    let first_audit = test_audit_file("winner-race-one");
    let second_audit = test_audit_file("winner-race-two");
    let first_stream = api_audit_stream_path(&first_audit);
    let second_stream = api_audit_stream_path(&second_audit);
    let reports = watchdog_report_collector();
    let owner = {
        let config = config.clone();
        let reports = std::sync::Arc::clone(&reports);
        let first_audit = first_audit.clone();
        let second_audit = second_audit.clone();
        thread::spawn(move || {
            install_thread_watchdog_sink(&reports);
            let mut client = test_http_client();
            let mut polls = 0u32;
            let first = client.call_model(&config, "owner-one", &first_audit, &mut || {
                polls += 1;
                if polls == 2 {
                    // Hold the transport thread past the watchdog budget.
                    release_rx.recv_timeout(Duration::from_secs(20)).unwrap();
                    return true;
                }
                false
            });
            first_done_tx
                .send(first.map(|response| response.content))
                .unwrap();
            // The second request runs on the same client right after the
            // first one returned; the latch must already be in effect.
            let mut config = config;
            config.timeout_secs = 5;
            client
                .call_model(&config, "owner-two", &second_audit, &mut || false)
                .map(|response| response.content)
        })
    };
    // Wait for request one's watchdog to win and pause before the poison.
    let started = Instant::now();
    let old_id = loop {
        if let Ok(doc) = read_api_audit_doc(&first_stream) {
            if let Some(id) = doc["events"]
                .as_array()
                .and_then(|events| events.iter().find(|e| e["type"] == "llm_request"))
                .and_then(|e| e["audit_request_id"].as_str())
            {
                break id.to_string();
            }
        }
        assert!(started.elapsed() < wait, "first request not audited");
        thread::sleep(Duration::from_millis(5));
    };
    *WATCHDOG_WON_HOOK.lock().unwrap() = Some((
        old_id.clone(),
        Box::new(move || {
            won_tx.send(()).unwrap();
            latch_rx.recv_timeout(wait).unwrap();
        }),
    ));
    won_rx.recv_timeout(Duration::from_secs(15)).unwrap();
    // The owner returns a timeout while the watchdog is still paused before
    // its own poison store.
    release_tx.send(()).unwrap();
    let first = first_done_rx.recv_timeout(wait).unwrap();
    assert_eq!(first, Err("model_timeout: stage=watchdog".to_string()));
    // The second request must be refused before any wire activity.
    let second_wire = second_wire_rx
        .recv_timeout(Duration::from_millis(500))
        .is_ok();
    latch_tx.send(()).unwrap();
    // The server exits on its own when no second connection ever arrives
    // (the fixed behaviour), so this send is best effort.
    let _ = second_send_tx.send(());
    let second = owner.join().unwrap();
    server.join().unwrap();
    crate::set_thread_model_watchdog_sink(None);
    assert!(
        !second_wire,
        "a confirmed wedge must not admit another network request on the poisoned client"
    );
    assert_eq!(
        second,
        Err("model_timeout: stage=transport_poisoned".to_string()),
        "second request must fail fast on the poisoned client"
    );
    let first_events = read_api_audit_doc(&first_stream).unwrap()["events"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    assert!(
        first_events
            .iter()
            .any(|e| e["type"] == "model_watchdog" && e["audit_request_id"] == old_id),
        "{first_events:?}"
    );
    let second_events = read_api_audit_doc(&second_stream).unwrap()["events"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    assert!(
        !second_events.iter().any(|e| e["type"] == "model_watchdog"),
        "{second_events:?}"
    );
    // The watchdog's own report still reaches the sink exactly once.
    let published = reports.lock().unwrap().clone();
    assert_eq!(published.len(), 1, "{published:?}");
    assert_eq!(published[0].audit_request_id, old_id);
    let _ = std::fs::remove_file(&first_stream);
    let _ = std::fs::remove_file(&first_audit);
    let _ = std::fs::remove_file(&second_stream);
    let _ = std::fs::remove_file(&second_audit);
}

/// The losing side keeps its silence *and* leaves the latch alone: the
/// watchdog is paused before firing, the owner completes first, and only
/// then is the watchdog let go. It must lose the arbitration, publish
/// nothing, and the client must stay healthy for a third request.
#[test]
fn a_watchdog_that_lost_the_arbitration_leaves_the_client_healthy() {
    let listener = match TcpListener::bind("127.0.0.1:0") {
        Ok(listener) => listener,
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => return,
        Err(error) => panic!("local test server bind failed: {error}"),
    };
    let addr = listener.local_addr().unwrap();
    let wait = Duration::from_secs(6);
    let (third_wire_tx, third_wire_rx) = std::sync::mpsc::channel();
    let (third_send_tx, third_send_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
    let (sampled_tx, sampled_rx) = std::sync::mpsc::channel();
    let (fire_tx, fire_rx) = std::sync::mpsc::channel();
    let server = thread::spawn(move || {
        let (mut first, _) = listener.accept().unwrap();
        first.set_read_timeout(Some(wait)).unwrap();
        read_http_request(&mut first);
        let _ = first.write_all(&http_json_response("200 OK", &success_body("first")));
        drop(first);
        // Requests two and three must both reach the model: the client was
        // never poisoned by the loser.
        for label in ["owner-two", "owner-three"] {
            let (mut stream, _) = listener.accept().unwrap();
            stream.set_read_timeout(Some(wait)).unwrap();
            assert!(read_http_request(&mut stream).contains(label));
            if label == "owner-three" {
                third_wire_tx.send(()).unwrap();
                let _ = third_send_rx.recv_timeout(wait);
            }
            let _ = stream.write_all(&http_json_response("200 OK", &success_body(label)));
        }
    });
    let config = local_config(addr, 1);
    let first_audit = test_audit_file("lost-race-one");
    let second_audit = test_audit_file("lost-race-two");
    let third_audit = test_audit_file("lost-race-three");
    let reports = watchdog_report_collector();
    let (second_done_tx, second_done_rx) = std::sync::mpsc::channel();
    let owner = {
        let config = config.clone();
        let reports = std::sync::Arc::clone(&reports);
        let first_audit = first_audit.clone();
        let second_audit = second_audit.clone();
        let third_audit = third_audit.clone();
        thread::spawn(move || {
            install_thread_watchdog_sink(&reports);
            let mut client = test_http_client();
            let mut polls = 0u32;
            let first = client.call_model(&config, "owner-one", &first_audit, &mut || {
                polls += 1;
                if polls == 2 {
                    // Hold the transport past the watchdog budget until the
                    // test has paused that watchdog before its fire point.
                    release_rx.recv_timeout(Duration::from_secs(20)).unwrap();
                    return true;
                }
                false
            });
            // The first request ends as cancelled: the owner released it.
            assert_eq!(
                first.map(|response| response.content),
                Err("cancelled_by_user".to_string())
            );
            let second = client
                .call_model(&config, "owner-two", &second_audit, &mut || false)
                .map(|response| response.content);
            second_done_tx.send(second).unwrap();
            client
                .call_model(&config, "owner-three", &third_audit, &mut || false)
                .map(|response| response.content)
        })
    };
    let started = Instant::now();
    let old_id = loop {
        if let Ok(doc) = read_api_audit_doc(&api_audit_stream_path(&first_audit)) {
            if let Some(id) = doc["events"]
                .as_array()
                .and_then(|events| events.iter().find(|e| e["type"] == "llm_request"))
                .and_then(|e| e["audit_request_id"].as_str())
            {
                break id.to_string();
            }
        }
        assert!(started.elapsed() < wait, "first request not audited");
        thread::sleep(Duration::from_millis(5));
    };
    // Pause the watchdog *before* it fires, let the owner complete, and run
    // a second request to completion while the watchdog is still paused.
    *WATCHDOG_FIRED_HOOK.lock().unwrap() = Some((
        old_id.clone(),
        Box::new(move || {
            sampled_tx.send(()).unwrap();
            fire_rx.recv_timeout(wait).unwrap();
        }),
    ));
    sampled_rx.recv_timeout(Duration::from_secs(15)).unwrap();
    release_tx.send(()).unwrap();
    let second = second_done_rx.recv_timeout(wait).unwrap();
    assert_eq!(second, Ok("owner-two".to_string()));
    // Let the loser go; it must find `Completed` and do nothing.
    fire_tx.send(()).unwrap();
    third_wire_rx.recv_timeout(wait).unwrap();
    third_send_tx.send(()).unwrap();
    let third = owner.join().unwrap();
    server.join().unwrap();
    crate::set_thread_model_watchdog_sink(None);
    assert!(
        watchdog_lost_arbitration_for(&old_id),
        "the paused watchdog must have lost the arbitration"
    );
    assert_eq!(
        third,
        Ok("owner-three".to_string()),
        "a client whose watchdog lost must stay healthy"
    );
    assert!(
        reports.lock().unwrap().is_empty(),
        "no sink report for a completed request"
    );
    let _ = std::fs::remove_file(&first_audit);
    let _ = std::fs::remove_file(&second_audit);
    let _ = std::fs::remove_file(&third_audit);
}

/// A transport failure must pair with the request that was *last*
/// dispatched: an image-excluded re-dispatch takes a new
/// `audit_request_id`, and the error that follows belongs to that request,
/// not to the abandoned one. The endpoint URL must stay out of the record.
#[test]
fn transport_error_pairs_with_the_last_prepared_request_id() {
    let listener = match TcpListener::bind("127.0.0.1:0") {
        Ok(listener) => listener,
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => return,
        Err(error) => panic!("local test server bind failed: {error}"),
    };
    let (config, request) = guarded_fixture(&listener);
    let audit = test_audit_file("revoked-error-id");
    let token = crate::ExternalRequestRevocation::new();
    REVOKE_ON_AUDIT.set(Some(token.clone()));
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let wire = read_http_request(&mut stream);
        assert!(wire.contains("data:image/png;base64,R1JFRU4="));
        assert!(!wire.contains("data:image/png;base64,UkVE"));
        // Drop after the real changed POST, before any response headers.
    });
    let failure = test_http_client()
        .stream_checked(
            &config,
            &request,
            Some(&|_| !token.is_revoked()),
            &audit,
            &mut || false,
            &mut |_| {},
        )
        .unwrap_err();
    server.join().unwrap();
    assert!(token.is_revoked());
    assert!(
        failure.starts_with("model_network_error: stage=response_headers"),
        "{failure}"
    );
    let events = read_api_audit_doc(&api_audit_stream_path(&audit)).unwrap()["events"]
        .as_array()
        .unwrap()
        .clone();
    let requests = events
        .iter()
        .filter(|e| e["type"] == "llm_request")
        .collect::<Vec<_>>();
    assert_eq!(requests.len(), 2);
    assert_ne!(
        requests[0]["audit_request_id"],
        requests[1]["audit_request_id"]
    );
    let error = events
        .iter()
        .find(|e| e["type"] == "llm_error")
        .expect("transport failure audited");
    assert!(!error.to_string().contains(&config.base_url));
    assert_eq!(error["audit_request_id"], requests[1]["audit_request_id"]);
    assert_eq!(error["error_kind"], "transport");
    assert_eq!(error["error"], "model_network_error");
    let _ = std::fs::remove_file(audit);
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
    let audit_file = test_audit_file("stream-execute");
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
            &audit_file,
            &std::sync::Arc::new(std::sync::Mutex::new(
                "model_request_test_stream".to_string(),
            )),
            &std::sync::Arc::default(),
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
    let audit_file = test_audit_file("stream-execute");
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
            &audit_file,
            &std::sync::Arc::new(std::sync::Mutex::new(
                "model_request_test_stream".to_string(),
            )),
            &std::sync::Arc::default(),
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
        blocking_fixture_stream(&stream, Duration::from_secs(3));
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
