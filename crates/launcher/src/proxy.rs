use std::net::SocketAddr;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

/// Domains redirected locally to avoid modifying any game files on disk.
const REDIRECT_DOMAINS: &[&str] = &[
    "hoyoverse.com",
    "mihoyo.com",
    "yuanshen.com",
    "genshinimpact.com",
    "bhsr.com",
];

/// Return true if the target host:port belongs to a game dispatch/auth endpoint.
pub fn is_dispatch_host(host_port: &str) -> bool {
    let host = host_port.split(':').next().unwrap_or(host_port).to_ascii_lowercase();
    REDIRECT_DOMAINS
        .iter()
        .any(|d| host == *d || host.ends_with(&format!(".{d}")))
}

/// Run a lightweight local HTTP/CONNECT proxy that redirects game dispatch hosts
/// to `dispatch_target` without altering any files in the client directory.
pub async fn serve_local_proxy(
    bind_addr: SocketAddr,
    dispatch_target: SocketAddr,
) -> Result<(), std::io::Error> {
    let listener = TcpListener::bind(bind_addr).await?;
    loop {
        let (mut client, _) = listener.accept().await?;
        tokio::spawn(async move {
            let mut buf = [0u8; 4096];
            let Ok(n) = client.read(&mut buf).await else {
                return;
            };
            if n == 0 {
                return;
            }
            let head = String::from_utf8_lossy(&buf[..n]);
            let first_line = head.lines().next().unwrap_or("");
            let mut parts = first_line.split_whitespace();
            let method = parts.next().unwrap_or("");
            let target = parts.next().unwrap_or("");
            eprintln!("[proxy] {method} {target}");

            if method.eq_ignore_ascii_case("CONNECT") && is_dispatch_host(target) {
                if let Ok(mut upstream) = TcpStream::connect(dispatch_target).await {
                    let _ = client
                        .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
                        .await;
                    let _ = tokio::io::copy_bidirectional(&mut client, &mut upstream).await;
                }
            } else if target.starts_with("http://") {
                let body = r#"{"code":0}"#;
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = client.write_all(resp.as_bytes()).await;
            } else {
                let _ = client
                    .write_all(b"HTTP/1.1 403 Forbidden\r\nConnection: close\r\n\r\n")
                    .await;
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_dispatch_domains_and_ignores_unrelated_hosts() {
        assert!(is_dispatch_host("sdk-os-static.hoyoverse.com:443"));
        assert!(is_dispatch_host("dispatchosglobal.yuanshen.com:443"));
        assert!(!is_dispatch_host("example.com:443"));
    }
}
