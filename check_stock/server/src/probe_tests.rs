use super::*;
use std::net::TcpListener;
use std::sync::mpsc;

/// A one-shot server that answers `reply` and hands back what it received.
fn fake_server(reply: &'static [u8]) -> (SocketAddr, mpsc::Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut request = vec![0u8; 1024];
        let n = stream.read(&mut request).unwrap_or(0);
        let _ = tx.send(String::from_utf8_lossy(&request[..n]).into_owned());
        let _ = stream.write_all(reply);
    });
    (addr, rx)
}

#[test]
fn servers_on_all_interfaces_are_asked_on_loopback() {
    let target = |s: &str| probe_target(s.parse().unwrap()).to_string();
    assert_eq!(target("0.0.0.0:8080"), "127.0.0.1:8080");
    assert_eq!(target("[::]:8080"), "[::1]:8080");
    assert_eq!(target("127.0.0.1:9000"), "127.0.0.1:9000");
    assert_eq!(target("192.168.178.20:8080"), "192.168.178.20:8080");
}

#[test]
fn a_200_is_healthy_and_the_request_is_plain() {
    let (addr, request) = fake_server(
        b"HTTP/1.1 200 OK\r\ncontent-type: application/json\r\n\r\n{\"status\":\"ok\"}",
    );
    assert_eq!(probe(addr, Duration::from_secs(2)), Ok(()));
    let request = request.recv().unwrap();
    assert!(
        request.starts_with("GET /api/health HTTP/1.1\r\n"),
        "{request}"
    );
    assert!(request.contains("\r\nHost: localhost\r\n"), "{request}");
}

#[test]
fn other_answers_are_unhealthy() {
    let (addr, _) = fake_server(b"HTTP/1.1 503 Service Unavailable\r\n\r\n");
    assert_eq!(
        probe(addr, Duration::from_secs(2)),
        Err("unhealthy: HTTP/1.1 503 Service Unavailable".to_string())
    );
    let (addr, _) = fake_server(b"SSH-2.0-OpenSSH\r\n");
    assert!(probe(addr, Duration::from_secs(2))
        .unwrap_err()
        .starts_with("unhealthy"));
    let (addr, _) = fake_server(b"200 HTTP/1.1\r\n");
    assert!(probe(addr, Duration::from_secs(2)).is_err());
    let (addr, _) = fake_server(b"");
    assert!(probe(addr, Duration::from_secs(2))
        .unwrap_err()
        .starts_with("empty answer"));
}

#[test]
fn no_server_is_unhealthy() {
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    // The listener is gone: nothing answers on that port.
    assert!(probe(port, Duration::from_secs(2))
        .unwrap_err()
        .starts_with("no answer"));
}

#[test]
fn a_server_that_never_answers_times_out() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let started = std::time::Instant::now();
    let result = probe(addr, Duration::from_millis(300));
    assert!(result.unwrap_err().starts_with("no answer"));
    assert!(started.elapsed() < Duration::from_secs(3));
    drop(listener);
}

/// The real middleware (host allowlist, headers) lets the probe through.
#[tokio::test(flavor = "multi_thread")]
async fn the_real_server_answers_the_probe() {
    use axum::routing::get;
    let routes = axum::Router::new().route(
        "/api/health",
        get(|| async { crate::http::health_response(Ok(())) }),
    );
    let allowed = std::sync::Arc::new(
        crate::config::HostAllowlist::new(&["stock.example.com".to_string()]).unwrap(),
    );
    let app = crate::http::with_middleware(routes, allowed);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let result = tokio::task::spawn_blocking(move || probe(addr, Duration::from_secs(5)))
        .await
        .unwrap();
    assert_eq!(result, Ok(()));
}
