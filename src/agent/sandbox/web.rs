//! Web tools share a short-lived forward proxy, never host networking or
//! host credentials. Each tunnel dials the exact public address we checked.
use super::Workspace;
#[cfg(target_os = "linux")]
use crate::error::INVALID;
use crate::error::Result;
use std::{
    io,
    net::{IpAddr, SocketAddr, UdpSocket},
    sync::Arc,
    time::Duration,
};
#[cfg(not(target_os = "linux"))]
use tokio::net::TcpStream as Client;
#[cfg(target_os = "linux")]
use tokio::net::UnixStream as Client;
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::{TcpStream, lookup_host},
    sync::{Semaphore, oneshot},
    time::timeout,
};

pub(in crate::agent) struct Gateway {
    #[cfg(target_os = "linux")]
    pub dir: std::path::PathBuf,
    #[cfg(target_os = "macos")]
    pub port: u16,
    _stop: oneshot::Sender<()>,
}

impl Workspace {
    pub(in crate::agent) fn enable_web(&mut self) -> Result<()> {
        #[cfg(target_os = "linux")]
        if self.node.is_none() {
            return Err(INVALID);
        }
        let (stop, mut stopped) = oneshot::channel::<()>();
        #[cfg(target_os = "linux")]
        let dir = self.scratch.parent().ok_or(INVALID)?.join("web");
        #[cfg(target_os = "linux")]
        let listener = {
            std::fs::create_dir(&dir)?;
            std::fs::write(dir.join("relay.cjs"), include_str!("web/relay.cjs"))?;
            std::os::unix::net::UnixListener::bind(dir.join("proxy.sock"))?
        };
        #[cfg(not(target_os = "linux"))]
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0))?;
        #[cfg(target_os = "macos")]
        let port = listener.local_addr()?.port();
        listener.set_nonblocking(true)?;
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .max_blocking_threads(6)
            .build()?;
        std::thread::Builder::new()
            .name("public-web".into())
            .spawn(move || {
                rt.block_on(async move {
                    #[cfg(target_os = "linux")]
                    let Ok(listener) = tokio::net::UnixListener::from_std(listener) else {
                        return;
                    };
                    #[cfg(not(target_os = "linux"))]
                    let Ok(listener) = tokio::net::TcpListener::from_std(listener) else {
                        return;
                    };
                    let capacity = Arc::new(Semaphore::new(24));
                    loop {
                        tokio::select! {
                            _=&mut stopped=>break,
                            next=listener.accept()=>{
                                let Ok((client,_))=next else{break};
                                let Ok(permit)=capacity.clone().try_acquire_owned()else{continue};
                                tokio::spawn(async move{
                                    let _permit=permit;
                                    let _ = proxy(client).await;
                                });
                            }
                        }
                    }
                });
                rt.shutdown_background();
            })?;
        self.web = Some(Gateway {
            #[cfg(target_os = "linux")]
            dir,
            #[cfg(target_os = "macos")]
            port,
            _stop: stop,
        });
        Ok(())
    }
}

fn public(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(ip) => {
            let [a, b, c, _] = ip.octets();
            !ip.is_private()
                && !ip.is_loopback()
                && !ip.is_link_local()
                && !ip.is_documentation()
                && !matches!(a, 0 | 224..=255)
                && !(a == 100 && (64..=127).contains(&b))
                && !(a == 198 && (b == 18 || b == 19))
                && !matches!((a, b, c), (192, 0, 0) | (192, 88, 99) | (168, 63, 129))
        }
        IpAddr::V6(ip) => {
            // Native unicast only. No IPv4 mappings, tunnels or metadata ranges.
            let [a, b, ..] = ip.segments();
            (0x2000..=0x3fff).contains(&a)
                && a != 0x2002
                && a != 0x3fff
                && !(a == 0x2001 && (b < 0x200 || b == 0xdb8))
        }
    }
}

fn host_allowed(name: &str) -> bool {
    let name = name.trim_end_matches('.').to_ascii_lowercase();
    if let Ok(ip) = name.parse() {
        return public(ip);
    }
    name.contains('.')
        && name.len() <= 253
        && ![
            ".localhost",
            ".local",
            ".internal",
            ".lan",
            ".home",
            ".invalid",
            ".test",
            ".onion",
            ".arpa",
        ]
        .iter()
        .any(|suffix| name.ends_with(suffix))
        && name.split('.').all(|part| {
            !part.is_empty()
                && part.len() <= 63
                && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
}

pub(in crate::agent) fn web_url(raw: &str) -> bool {
    let Ok(url) = reqwest::Url::parse(raw) else {
        return false;
    };
    matches!(url.scheme(), "http" | "https")
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none()
        && url
            .host_str()
            .is_some_and(|name| host_allowed(name.trim_matches(['[', ']'])))
        && raw.len() <= 4096
        && !raw.chars().any(char::is_control)
}

fn denied() -> io::Error {
    io::ErrorKind::PermissionDenied.into()
}
async fn resolve(name: &str, port: u16) -> io::Result<Vec<SocketAddr>> {
    if !host_allowed(name) {
        return Err(denied());
    }
    let mut list = lookup_host((name, port)).await?.collect::<Vec<_>>();
    if list.is_empty()
        || list
            .iter()
            .any(|addr| !public(addr.ip()) || UdpSocket::bind((addr.ip(), 0)).is_ok())
    {
        return Err(denied());
    }
    list.sort_by_key(|addr| addr.is_ipv6());
    Ok(list)
}

async fn header(client: &mut Client) -> io::Result<String> {
    let mut buf = Vec::with_capacity(512);
    while buf.len() < 16384 {
        buf.push(client.read_u8().await?);
        if buf.ends_with(b"\r\n\r\n") {
            let first = buf.split(|c| *c == b'\r').next().ok_or_else(denied)?;
            return std::str::from_utf8(first)
                .map(str::to_owned)
                .map_err(|_| denied());
        }
    }
    Err(denied())
}
async fn relay(
    mut from: impl AsyncRead + Unpin,
    mut to: impl AsyncWrite + Unpin,
) -> io::Result<()> {
    // Stream to EOF. The owning task tears down the proxy on stop or timeout.
    tokio::io::copy(&mut from, &mut to).await?;
    to.shutdown().await
}
async fn connect(line: &str) -> io::Result<(TcpStream, Option<String>)> {
    let mut words = line.split(' ');
    let method = words.next().ok_or_else(denied)?;
    let target = words.next().ok_or_else(denied)?;
    if !matches!(words.next(), Some("HTTP/1.1" | "HTTP/1.0")) || words.next().is_some() {
        return Err(denied());
    }
    let (host, port, request) = match method {
        "CONNECT" => {
            let authority = target
                .parse::<http::uri::Authority>()
                .map_err(|_| denied())?;
            if authority.port_u16() != Some(443) || target.contains('@') {
                return Err(denied());
            }
            (
                authority.host().trim_matches(['[', ']']).to_owned(),
                443,
                None,
            )
        }
        "GET" | "HEAD" if web_url(target) => {
            let url = reqwest::Url::parse(target).map_err(|_| denied())?;
            if url.scheme() != "http" {
                return Err(denied());
            }
            let host = url.host_str().ok_or_else(denied)?;
            let path = match url.query() {
                Some(q) => format!("{}?{q}", url.path()),
                None => url.path().to_owned(),
            };
            let data = format!(
                "{method} {path} HTTP/1.1\r\nHost: {host}\r\nUser-Agent: Kea/1\r\nAccept: */*\r\nConnection: close\r\n\r\n"
            );
            (host.trim_matches(['[', ']']).to_owned(), 80, Some(data))
        }
        _ => return Err(denied()),
    };
    let addresses = resolve(&host, port).await?;
    let server = TcpStream::connect(addresses.as_slice()).await?;
    Ok((server, request))
}

async fn proxy(mut client: Client) -> io::Result<()> {
    let line = timeout(Duration::from_secs(5), header(&mut client)).await??;
    let (mut upstream, request) = match timeout(Duration::from_secs(8), connect(&line)).await {
        Ok(Ok(ok)) => ok,
        _ => {
            return client
                .write_all(
                    b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                )
                .await;
        }
    };
    if let Some(data) = request {
        upstream.write_all(data.as_bytes()).await?;
        return relay(upstream, client).await;
    }
    client
        .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
        .await?;
    let (read, write) = tokio::io::split(client);
    let (from, to) = upstream.into_split();
    tokio::try_join!(relay(read, to), relay(from, write))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn routability_and_url_validation() {
        for target in [
            "0.0.0.0",
            "10.2.3.4",
            "100.64.0.1",
            "127.0.0.2",
            "198.18.9.1",
            "224.0.0.11",
            "192.168.0.1",
            "169.254.169.254",
            "::1",
            "::ffff:127.0.0.1",
            "2002:7f00:1::1",
            "fe80::1",
            "fd00::2",
            "2001:db8::1",
        ] {
            assert!(!public(target.parse().unwrap()), "{target}");
        }
        for url in [
            "file:///etc/hosts",
            "https://127.1",
            "https://user@example.com/",
            "https://[::1]",
            "https://metadata.google.internal/",
            "https://localhost/",
            "https://example.com:8443",
            "https://0x7f000001/",
        ] {
            assert!(!web_url(url), "{url}");
        }
        assert!(web_url("https://example.com/index.html"));
        assert!(web_url("http://example.org"));
        assert!(public("2606:4700:4700::1111".parse().unwrap()));
    }
}
