//! Opening WebSockets (gateway, voice gateway, remote auth).
//!
//! `tokio_tungstenite::connect_async` resolves the host on tokio's blocking
//! pool and then tries the addresses ONE AFTER THE OTHER with no per-address
//! timeout. On a network whose IPv6 route is broken (common on home routers
//! and after switching networks) the first address is an AAAA record that
//! swallows the SYN, so the whole connect budget was spent on it and the
//! IPv4 addresses were never tried: the gateway never came up while REST
//! (hyper races the address families after 300 ms) worked fine. Here the
//! host is resolved on a detached thread (quit never waits for it) and the
//! addresses are raced "Happy Eyeballs" style (RFC 8305): families
//! interleaved, a new attempt every [`ATTEMPT_DELAY`] while the earlier ones
//! are still pending, first success wins.

use std::future::Future;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use futures::StreamExt;
use futures::stream::FuturesUnordered;
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::handshake::client::Response;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

use crate::error::{Error, Result};

/// Delay before the next address is tried while earlier ones are pending.
pub const ATTEMPT_DELAY: Duration = Duration::from_millis(250);

pub type WsStream = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// Resolves, races the addresses and runs the TLS + WebSocket handshakes.
/// The caller bounds the whole thing with a timeout.
pub async fn connect<R>(request: R, config: Option<WebSocketConfig>) -> Result<(WsStream, Response)>
where
    R: IntoClientRequest + Unpin,
{
    let request = request.into_client_request()?;
    let uri = request.uri();
    let host = uri
        .host()
        .ok_or_else(|| Error::Protocol("WebSocket URL without a host".into()))?
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_owned();
    let port = uri.port_u16().unwrap_or(match uri.scheme_str() {
        Some("wss") => 443,
        _ => 80,
    });
    let addrs = resolve(host, port).await?;
    let tcp = race(interleave(addrs), ATTEMPT_DELAY, TcpStream::connect).await?;
    let _ = tcp.set_nodelay(true);
    let (ws, resp) =
        tokio_tungstenite::client_async_tls_with_config(request, tcp, config, None).await?;
    Ok((ws, resp))
}

/// Resolves on a detached thread: `getaddrinfo` cannot be cancelled, and a
/// task parked on tokio's blocking pool would hold up quitting (iced's
/// runtime waits for every blocking task when it is dropped).
async fn resolve(host: String, port: u16) -> Result<Vec<SocketAddr>> {
    if let Ok(ip) = host.parse::<IpAddr>() {
        return Ok(vec![SocketAddr::new(ip, port)]);
    }
    let (tx, rx) = tokio::sync::oneshot::channel();
    std::thread::Builder::new()
        .name("ws-resolve".into())
        .spawn(move || {
            let r = std::net::ToSocketAddrs::to_socket_addrs(&(host.as_str(), port))
                .map(|a| a.collect::<Vec<_>>());
            let _ = tx.send(r);
        })
        .map_err(Error::Io)?;
    match rx.await {
        Ok(Ok(addrs)) if !addrs.is_empty() => Ok(addrs),
        Ok(Ok(_)) => Err(Error::Protocol("host resolved to no address".into())),
        Ok(Err(e)) => Err(Error::Io(e)),
        Err(_) => Err(Error::Protocol("resolver thread ended".into())),
    }
}

/// Orders addresses by alternating families, starting with the family of
/// the resolver's first choice (RFC 8305 §4).
pub fn interleave(addrs: Vec<SocketAddr>) -> Vec<SocketAddr> {
    let first_v6 = addrs.first().is_some_and(SocketAddr::is_ipv6);
    let (mut a, mut b): (Vec<_>, Vec<_>) = addrs.into_iter().partition(|x| x.is_ipv6() == first_v6);
    a.reverse();
    b.reverse();
    let mut out = Vec::with_capacity(a.len() + b.len());
    loop {
        match (a.pop(), b.pop()) {
            (None, None) => break,
            (x, y) => out.extend(x.into_iter().chain(y)),
        }
    }
    out
}

/// Starts `connect` for each address in order, the next one after `stagger`
/// (or as soon as an attempt fails), and returns the first success. Fails
/// with the last error once every attempt failed.
pub async fn race<T, F, Fut>(
    addrs: Vec<SocketAddr>,
    stagger: Duration,
    mut connect: F,
) -> io::Result<T>
where
    F: FnMut(SocketAddr) -> Fut,
    Fut: Future<Output = io::Result<T>>,
{
    let mut next = addrs.into_iter();
    let mut pending = FuturesUnordered::new();
    let mut last_err: Option<io::Error> = None;
    loop {
        if pending.is_empty() {
            match next.next() {
                Some(a) => pending.push(connect(a)),
                None => {
                    return Err(last_err.unwrap_or_else(|| {
                        io::Error::new(io::ErrorKind::NotFound, "no address to connect to")
                    }));
                }
            }
        }
        let more = !next.as_slice().is_empty();
        tokio::select! {
            r = pending.next() => match r {
                Some(Ok(s)) => return Ok(s),
                Some(Err(e)) => {
                    last_err = Some(e);
                    if let Some(a) = next.next() {
                        pending.push(connect(a));
                    }
                }
                None => {}
            },
            _ = tokio::time::sleep(stagger), if more => {
                if let Some(a) = next.next() {
                    pending.push(connect(a));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v4(n: u8) -> SocketAddr {
        SocketAddr::from(([10, 0, 0, n], 443))
    }
    fn v6(n: u16) -> SocketAddr {
        SocketAddr::from(([0x2001, 0xdb8, 0, 0, 0, 0, 0, n], 443))
    }

    /// rustls needs exactly one crypto provider compiled in. With none, the
    /// first `wss://` connection panicked and killed the gateway task, so the
    /// app showed "Connecting to Discord…" forever.
    #[tokio::test]
    async fn wss_handshake_fails_with_an_error_not_a_panic() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move { drop(listener.accept().await) });
        let r = super::connect(format!("wss://127.0.0.1:{port}/"), None).await;
        assert!(r.is_err());
    }

    #[test]
    fn families_alternate_starting_with_the_first() {
        assert_eq!(
            interleave(vec![v6(1), v6(2), v6(3), v4(1), v4(2)]),
            vec![v6(1), v4(1), v6(2), v4(2), v6(3)]
        );
        assert_eq!(
            interleave(vec![v4(1), v6(1), v4(2)]),
            vec![v4(1), v6(1), v4(2)]
        );
        assert!(interleave(vec![]).is_empty());
    }

    /// A black-holed first address (never answers) must not keep the next
    /// one from being tried.
    #[tokio::test]
    async fn a_hanging_address_does_not_block_the_next() {
        let started = tokio::time::Instant::now();
        let got = race(vec![v6(1), v4(1)], ATTEMPT_DELAY, |a| async move {
            if a.is_ipv6() {
                std::future::pending::<io::Result<SocketAddr>>().await
            } else {
                Ok(a)
            }
        })
        .await
        .unwrap();
        assert_eq!(got, v4(1));
        assert!(started.elapsed() < Duration::from_secs(1));
    }

    #[tokio::test]
    async fn a_failed_attempt_starts_the_next_at_once_and_all_failing_errors() {
        let started = tokio::time::Instant::now();
        let got = race(
            vec![v4(1), v4(2)],
            Duration::from_secs(30),
            |a| async move {
                if a == v4(1) {
                    Err(io::Error::new(io::ErrorKind::ConnectionRefused, "refused"))
                } else {
                    Ok(a)
                }
            },
        )
        .await
        .unwrap();
        assert_eq!(got, v4(2));
        assert!(started.elapsed() < Duration::from_secs(1));

        let err = race(vec![v4(1), v4(2)], ATTEMPT_DELAY, |_| async {
            Err::<(), _>(io::Error::new(io::ErrorKind::ConnectionRefused, "refused"))
        })
        .await
        .unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::ConnectionRefused);
        let none = race(vec![], ATTEMPT_DELAY, |_| async { Ok(()) }).await;
        assert!(none.is_err());
    }
}
