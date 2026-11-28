//! `check_stock_server health`: asks a running server for `/api/health`,
//! for container health checks (the image has no curl or wget).
//!
//! Plain HTTP/1.1 over a TCP connection to loopback, with the `Host` header
//! `localhost` (always allowed by the host allowlist). Only the status line
//! of the answer is read; nothing leaves the machine.

use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream};
use std::time::Duration;

/// How long the probe waits for the connection and the answer.
pub const PROBE_TIMEOUT: Duration = Duration::from_secs(5);
/// Most bytes of the answer read (the status line is at the start).
const MAX_ANSWER: u64 = 4096;

/// Where to ask a server bound to `bind`: the same port on loopback when it
/// listens on all interfaces (`0.0.0.0` / `[::]`), else its own address.
pub fn probe_target(bind: SocketAddr) -> SocketAddr {
    let ip = match bind.ip() {
        IpAddr::V4(ip) if ip.is_unspecified() => IpAddr::V4(Ipv4Addr::LOCALHOST),
        IpAddr::V6(ip) if ip.is_unspecified() => IpAddr::V6(Ipv6Addr::LOCALHOST),
        ip => ip,
    };
    SocketAddr::new(ip, bind.port())
}

/// `Ok` when the server at `target` answers `GET /api/health` with 200
/// within `timeout`; otherwise what went wrong.
pub fn probe(target: SocketAddr, timeout: Duration) -> Result<(), String> {
    let mut stream = TcpStream::connect_timeout(&target, timeout)
        .map_err(|e| format!("no answer from {target}: {e}"))?;
    let io = |e: std::io::Error| format!("no answer from {target}: {e}");
    stream.set_read_timeout(Some(timeout)).map_err(io)?;
    stream.set_write_timeout(Some(timeout)).map_err(io)?;
    stream
        .write_all(
            b"GET /api/health HTTP/1.1\r\nHost: localhost\r\n\
              User-Agent: check_stock_server-health\r\nConnection: close\r\n\r\n",
        )
        .map_err(io)?;
    let mut answer = Vec::new();
    stream
        .take(MAX_ANSWER)
        .read_to_end(&mut answer)
        .map_err(io)?;
    let status_line = answer
        .split(|b| *b == b'\n')
        .next()
        .map(|line| String::from_utf8_lossy(line).trim().to_string())
        .unwrap_or_default();
    let mut parts = status_line.split_whitespace();
    match (parts.next(), parts.next()) {
        (Some(version), Some("200")) if version.starts_with("HTTP/") => Ok(()),
        _ if status_line.is_empty() => Err(format!("empty answer from {target}")),
        _ => Err(format!("unhealthy: {status_line}")),
    }
}

#[cfg(test)]
#[path = "probe_tests.rs"]
mod tests;
