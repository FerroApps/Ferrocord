//! Gateway recovery against a local mock WebSocket server (no real
//! account): zombie connections, dropped sockets, expired sessions,
//! unreadable events, a slow app and a session that never starts.
#![allow(clippy::result_large_err)] // tungstenite handshake callback signature

mod common;

use std::sync::Arc;
use std::time::Duration;

use common::{Response, http};
use ferrocord::auth::secrets::Secret;
use ferrocord::net::gateway::{self, GatewayConfig, GatewayHandle, Timeouts};
use ferrocord::net::model::Snowflake;
use ferrocord::net::rest::RestClient;
use ferrocord::net::types::ClientProperties;
use ferrocord::net::{ConnectionState, Event};
use futures::{SinkExt, Stream, StreamExt};
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message as Ws;
use tokio_tungstenite::tungstenite::handshake::server::{Request, Response as WsResponse};
use tokio_tungstenite::tungstenite::protocol::CloseFrame;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;

const TOKEN: &str = "test-token-not-real";
const STEP: Duration = Duration::from_secs(10);
const CHANNEL: &str = "4000000000000000002";

type Server = WebSocketStream<TcpStream>;

async fn listen() -> (TcpListener, String) {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}", l.local_addr().unwrap());
    (l, url)
}

async fn accept(l: &TcpListener) -> (Server, String) {
    let (sock, _) = tokio::time::timeout(STEP, l.accept())
        .await
        .expect("client did not reconnect")
        .unwrap();
    let mut uri = String::new();
    let ws = tokio_tungstenite::accept_hdr_async(sock, |req: &Request, resp: WsResponse| {
        uri = req.uri().to_string();
        Ok(resp)
    })
    .await
    .unwrap();
    (ws, uri)
}

/// Next text frame from the client as JSON (`None` once it closed).
async fn recv_json(ws: &mut Server) -> Option<Value> {
    loop {
        let m = tokio::time::timeout(STEP, ws.next())
            .await
            .expect("timed out waiting for client frame")?
            .ok()?;
        match m {
            Ws::Text(t) => return Some(serde_json::from_str(t.as_str()).unwrap()),
            Ws::Close(_) => return None,
            _ => {}
        }
    }
}

async fn recv_op(ws: &mut Server, op: u64) -> Value {
    loop {
        let v = recv_json(ws).await.expect("client closed");
        if v["op"] == op {
            return v;
        }
    }
}

async fn send(ws: &mut Server, v: Value) {
    ws.send(Ws::text(v.to_string())).await.unwrap();
}

fn hello(interval: u64) -> Value {
    json!({"op": 10, "d": {"heartbeat_interval": interval}})
}

fn ready_data(resume_url: &str) -> Value {
    let mut d: Value = serde_json::from_str(
        &std::fs::read_to_string(format!(
            "{}/tests/fixtures/ready.json",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap(),
    )
    .unwrap();
    d["resume_gateway_url"] = json!(resume_url);
    d["session_id"] = json!("session-abc");
    d
}

fn ready(seq: u64, resume_url: &str) -> Value {
    json!({"op": 0, "t": "READY", "s": seq, "d": ready_data(resume_url)})
}

fn message_data(id: u64, author: u64, content: &str) -> Value {
    json!({
        "id": id.to_string(), "channel_id": CHANNEL, "guild_id": "2000000000000000001",
        "content": content, "author": {"id": author.to_string(), "username": "alice.dev"},
        "attachments": [], "embeds": [], "mentions": [], "type": 0
    })
}

fn message(seq: u64, id: u64, content: &str) -> Value {
    json!({"op": 0, "t": "MESSAGE_CREATE", "s": seq, "d": message_data(id, 1000000000000000002, content)})
}

fn resumed(seq: u64) -> Value {
    json!({"op": 0, "t": "RESUMED", "s": seq, "d": {}})
}

fn client(url: &str, timeouts: Timeouts) -> impl Stream<Item = Event> + Unpin {
    Box::pin(gateway::spawn(GatewayConfig {
        url: url.to_owned(),
        token: Secret::new(TOKEN),
        zlib: false,
        properties: ClientProperties::default(),
        handle: GatewayHandle::default(),
        timeouts,
    }))
}

async fn expect<S: Stream<Item = Event> + Unpin>(
    s: &mut S,
    what: &str,
    pred: impl Fn(&Event) -> bool,
) -> Event {
    let deadline = tokio::time::Instant::now() + STEP;
    loop {
        let ev = tokio::time::timeout_at(deadline, s.next())
            .await
            .unwrap_or_else(|_| panic!("timed out waiting for {what}"))
            .unwrap_or_else(|| panic!("stream ended waiting for {what}"));
        if pred(&ev) {
            return ev;
        }
    }
}

fn is_message(e: &Event, content: &str) -> bool {
    matches!(e, Event::MessageCreate(m) if m.content == content)
}

fn is_connected(e: &Event) -> bool {
    matches!(e, Event::Connection(ConnectionState::Connected))
}

/// (1) The server stops acknowledging heartbeats: the client closes the
/// zombie with a non-1000 code (so the session stays resumable), RESUMEs on
/// the resume URL with the last seq, and events after RESUMED reach the app.
#[tokio::test]
async fn missing_heartbeat_ack_resumes_and_keeps_delivering() {
    let (l, url) = listen().await;
    let ru = format!("{url}/resume");
    let mut c = client(&url, Timeouts::default());
    let server = tokio::spawn(async move {
        let (mut ws, _) = accept(&l).await;
        send(&mut ws, hello(1_000)).await;
        recv_op(&mut ws, 2).await;
        send(&mut ws, ready(3, &ru)).await;
        recv_op(&mut ws, 1).await;
        send(&mut ws, json!({"op": 11})).await;
        // From here on: silence. The client must give up on this socket
        // with a resumable close code.
        let code = loop {
            match tokio::time::timeout(STEP, ws.next())
                .await
                .expect("client kept the zombie")
            {
                Some(Ok(Ws::Close(f))) => break f.map(|f| u16::from(f.code)),
                Some(Ok(_)) => {}
                other => panic!("socket ended without a close frame: {other:?}"),
            }
        };
        assert_eq!(code, Some(4000), "zombie must not be closed with 1000");
        let (mut ws2, uri) = accept(&l).await;
        assert!(uri.starts_with("/resume"), "resumed on {uri}");
        send(&mut ws2, hello(45_000)).await;
        let r = recv_op(&mut ws2, 6).await;
        assert_eq!(r["d"]["session_id"], "session-abc");
        assert_eq!(r["d"]["seq"], 3);
        send(&mut ws2, resumed(4)).await;
        send(
            &mut ws2,
            message(5, 5000000000000000201, "after the resume"),
        )
        .await;
        let _ = tokio::time::timeout(STEP, ws2.next()).await;
    });
    expect(&mut c, "READY", |e| matches!(e, Event::Ready(_))).await;
    expect(&mut c, "Reconnecting", |e| {
        matches!(e, Event::Connection(ConnectionState::Reconnecting { .. }))
    })
    .await;
    expect(&mut c, "Connected after resume", is_connected).await;
    expect(&mut c, "RESUMED", |e| matches!(e, Event::Resumed)).await;
    expect(&mut c, "message after resume", |e| {
        is_message(e, "after the resume")
    })
    .await;
    drop(c);
    server.await.unwrap();
}

enum Cut {
    /// Close frame 4000 (unknown error).
    Close4000,
    /// TCP closed without a close frame (seen as 1006).
    Abrupt,
}

async fn resumes_after(how: Cut) {
    let (l, url) = listen().await;
    let ru = format!("{url}/resume");
    let mut c = client(&url, Timeouts::default());
    let server = tokio::spawn(async move {
        let (mut ws, _) = accept(&l).await;
        send(&mut ws, hello(45_000)).await;
        recv_op(&mut ws, 2).await;
        send(&mut ws, ready(1, &ru)).await;
        send(&mut ws, message(2, 5000000000000000301, "before")).await;
        match how {
            Cut::Close4000 => {
                ws.send(Ws::Close(Some(CloseFrame {
                    code: CloseCode::Library(4000),
                    reason: "".into(),
                })))
                .await
                .unwrap();
                drop(ws);
            }
            Cut::Abrupt => {
                // Drop the TCP stream under the WebSocket: no close frame.
                drop(ws.into_inner());
            }
        }
        let (mut ws2, uri) = accept(&l).await;
        assert!(uri.starts_with("/resume"), "resumed on {uri}");
        send(&mut ws2, hello(45_000)).await;
        let r = recv_op(&mut ws2, 6).await;
        assert_eq!(r["d"]["seq"], 2);
        send(&mut ws2, message(3, 5000000000000000302, "replayed")).await;
        send(&mut ws2, resumed(4)).await;
        send(&mut ws2, message(5, 5000000000000000303, "live again")).await;
        let _ = tokio::time::timeout(STEP, ws2.next()).await;
    });
    expect(&mut c, "first message", |e| is_message(e, "before")).await;
    expect(&mut c, "replayed message", |e| is_message(e, "replayed")).await;
    expect(&mut c, "RESUMED", |e| matches!(e, Event::Resumed)).await;
    expect(&mut c, "live message", |e| is_message(e, "live again")).await;
    drop(c);
    server.await.unwrap();
}

/// (2a) Close code 4000 keeps the session: RESUME.
#[tokio::test]
async fn close_4000_resumes() {
    resumes_after(Cut::Close4000).await;
}

/// (2b) The TCP connection vanishes without a close frame (1006): RESUME.
#[tokio::test]
async fn abrupt_tcp_drop_resumes() {
    resumes_after(Cut::Abrupt).await;
}

/// (3) The usual laptop-wakes-up case: the socket died, the RESUME is
/// refused with op 9 `d: false` (session expired): the client forgets the
/// session, waits 1-5 s and IDENTIFYs on the base URL; READY follows.
#[tokio::test]
async fn invalid_session_after_resume_reidentifies() {
    let (l, url) = listen().await;
    let ru = format!("{url}/resume");
    let mut c = client(&url, Timeouts::default());
    let server = tokio::spawn(async move {
        let (mut ws, _) = accept(&l).await;
        send(&mut ws, hello(45_000)).await;
        recv_op(&mut ws, 2).await;
        send(&mut ws, ready(7, &ru)).await;
        drop(ws.into_inner());
        let (mut ws2, uri) = accept(&l).await;
        assert!(uri.starts_with("/resume"));
        send(&mut ws2, hello(45_000)).await;
        recv_op(&mut ws2, 6).await;
        send(&mut ws2, json!({"op": 9, "d": false})).await;
        let (mut ws3, uri) = accept(&l).await;
        assert!(
            !uri.starts_with("/resume"),
            "a new session uses the base URL: {uri}"
        );
        send(&mut ws3, hello(45_000)).await;
        let id = recv_op(&mut ws3, 2).await;
        assert_eq!(id["d"]["token"], TOKEN);
        send(&mut ws3, ready(1, &ru)).await;
        send(&mut ws3, message(2, 5000000000000000401, "fresh session")).await;
        let _ = tokio::time::timeout(STEP, ws3.next()).await;
    });
    expect(&mut c, "first READY", |e| matches!(e, Event::Ready(_))).await;
    expect(&mut c, "second READY", |e| matches!(e, Event::Ready(_))).await;
    expect(&mut c, "message", |e| is_message(e, "fresh session")).await;
    drop(c);
    server.await.unwrap();
}

/// (4) Garbage frames and events we cannot read are skipped; the
/// connection stays up and later events still arrive.
#[tokio::test]
async fn unreadable_events_are_skipped() {
    let (l, url) = listen().await;
    let mut c = client(&url, Timeouts::default());
    let server = tokio::spawn(async move {
        let (mut ws, _) = accept(&l).await;
        send(&mut ws, hello(45_000)).await;
        recv_op(&mut ws, 2).await;
        send(&mut ws, ready(1, "ws://unused")).await;
        ws.send(Ws::text("{not json")).await.unwrap();
        ws.send(Ws::binary(vec![0xff, 0x00, 0x13])).await.unwrap();
        send(
            &mut ws,
            json!({"op": 0, "t": "MESSAGE_CREATE", "s": 2,
                   "d": {"id": {"bad": true}, "channel_id": CHANNEL, "content": "private words"}}),
        )
        .await;
        send(
            &mut ws,
            json!({"op": 0, "t": "READY_SUPPLEMENTAL", "s": 3,
                   "d": {"merged_members": "nope", "guilds": 5}}),
        )
        .await;
        send(
            &mut ws,
            json!({"op": 0, "t": "SOMETHING_NEW", "s": 4, "d": [1, 2, 3]}),
        )
        .await;
        send(&mut ws, message(5, 5000000000000000501, "still alive")).await;
        // The connection was never dropped for it.
        assert!(
            tokio::time::timeout(Duration::from_millis(500), l.accept())
                .await
                .is_err()
        );
        let _ = tokio::time::timeout(STEP, ws.next()).await;
    });
    expect(&mut c, "READY", |e| matches!(e, Event::Ready(_))).await;
    let ev = expect(&mut c, "a later event", |e| {
        matches!(e, Event::MessageCreate(_) | Event::Connection(_))
    })
    .await;
    assert!(is_message(&ev, "still alive"), "{ev:?}");
    drop(c);
    server.await.unwrap();
}

/// One unreadable guild or channel no longer costs the whole READY.
#[tokio::test]
async fn ready_with_unreadable_items_still_loads() {
    let (l, url) = listen().await;
    let mut c = client(&url, Timeouts::default());
    let server = tokio::spawn(async move {
        let (mut ws, _) = accept(&l).await;
        send(&mut ws, hello(45_000)).await;
        recv_op(&mut ws, 2).await;
        let mut d = ready_data("ws://unused");
        d["guilds"]
            .as_array_mut()
            .unwrap()
            .insert(0, json!({"id": ["odd"]}));
        // Keep `merged_members` aligned with the guilds, as Discord does.
        if let Some(mm) = d["merged_members"].as_array_mut() {
            mm.insert(0, json!([]));
        }
        d["private_channels"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id": 5, "type": "weird"}));
        d["read_state"] = json!("unexpected");
        send(&mut ws, json!({"op": 0, "t": "READY", "s": 1, "d": d})).await;
        let _ = tokio::time::timeout(STEP, ws.next()).await;
    });
    let Event::Ready(r) = expect(&mut c, "READY", |e| matches!(e, Event::Ready(_))).await else {
        unreachable!()
    };
    drop(c);
    server.await.unwrap();
    // The fixture's two available guilds (the third is unavailable).
    assert_eq!(r.guilds.len(), 2);
    assert!(!r.channels.is_empty());
    assert!(
        r.my_roles
            .iter()
            .all(|(g, _)| r.guilds.iter().any(|x| x.id == *g))
    );
}

/// (5) READY then live MESSAGE_CREATEs, while a message is sent over REST
/// at the same time: both directions work.
#[tokio::test]
async fn messages_arrive_while_sending_over_rest() {
    let rest_server = http(Arc::new(|req, _| {
        if req.method == "POST" && req.path == format!("/channels/{CHANNEL}/messages") {
            let body: Value = serde_json::from_str(&req.body).unwrap();
            let mut m = message_data(5000000000000000601, 1000000000000000001, "outgoing");
            m["nonce"] = body["nonce"].clone();
            Response::json(200, m)
        } else {
            Response::json(404, json!({"message": "Unknown"}))
        }
    }))
    .await;
    let rest =
        RestClient::new(&rest_server.base(), "http://cdn", Some(Secret::new(TOKEN))).unwrap();
    let (l, url) = listen().await;
    let mut c = client(&url, Timeouts::default());
    let (go_tx, go_rx) = tokio::sync::oneshot::channel::<()>();
    let server = tokio::spawn(async move {
        let (mut ws, _) = accept(&l).await;
        send(&mut ws, hello(45_000)).await;
        recv_op(&mut ws, 2).await;
        send(&mut ws, ready(1, "ws://unused")).await;
        go_rx.await.unwrap();
        // Our own message echoed by the gateway, then the reply.
        let mut own = message_data(5000000000000000601, 1000000000000000001, "outgoing");
        own["nonce"] = json!("n-1");
        send(
            &mut ws,
            json!({"op": 0, "t": "MESSAGE_CREATE", "s": 2, "d": own}),
        )
        .await;
        send(&mut ws, message(3, 5000000000000000602, "the reply")).await;
        let _ = tokio::time::timeout(STEP, ws.next()).await;
    });
    expect(&mut c, "READY", |e| matches!(e, Event::Ready(_))).await;
    let sent = rest
        .send_message(Snowflake(4000000000000000002), "outgoing", "n-1", None)
        .await
        .unwrap();
    assert_eq!(sent.nonce.as_deref(), Some("n-1"));
    go_tx.send(()).unwrap();
    expect(&mut c, "echo", |e| is_message(e, "outgoing")).await;
    expect(&mut c, "reply", |e| is_message(e, "the reply")).await;
    assert_eq!(rest_server.recorded().len(), 1);
    drop(c);
    server.await.unwrap();
}

/// A slow app (stream not polled for a while, more events queued than the
/// channel holds) must not stall the heartbeats: the socket loop never
/// waits for the app.
#[tokio::test]
async fn heartbeats_continue_while_the_app_is_busy() {
    const BURST: u64 = 1_000;
    let (l, url) = listen().await;
    let mut c = client(&url, Timeouts::default());
    let (done_tx, done_rx) = tokio::sync::oneshot::channel::<()>();
    let server = tokio::spawn(async move {
        let (mut ws, _) = accept(&l).await;
        send(&mut ws, hello(1_000)).await;
        recv_op(&mut ws, 2).await;
        send(&mut ws, ready(1, "ws://unused")).await;
        for i in 0..BURST {
            send(&mut ws, message(2 + i, 5000000000000010000 + i, "burst")).await;
        }
        // At least three heartbeats, all answered, while the app reads
        // nothing; their sequence never goes back and reaches the end of the
        // burst (the socket keeps reading even though the app does not). The
        // first ones may carry an earlier sequence on a slow machine, where
        // the client is still reading the burst when its first beat is due.
        let mut beats = 0;
        let mut last = 0;
        while beats < 3 || last != 1 + BURST {
            assert!(
                beats < 20,
                "the burst was never fully read (last seq {last})"
            );
            let hb = tokio::time::timeout(Duration::from_secs(3), recv_op(&mut ws, 1))
                .await
                .expect("heartbeats stalled behind the app");
            let seq = hb["d"].as_u64().expect("heartbeat carries a sequence");
            assert!(
                seq >= last && seq <= 1 + BURST,
                "sequence {seq} after {last}"
            );
            last = seq;
            beats += 1;
            send(&mut ws, json!({"op": 11})).await;
        }
        // No reconnect happened.
        assert!(
            tokio::time::timeout(Duration::from_millis(200), l.accept())
                .await
                .is_err()
        );
        let _ = done_tx.send(());
        let _ = tokio::time::timeout(STEP, ws.next()).await;
    });
    expect(&mut c, "READY", |e| matches!(e, Event::Ready(_))).await;
    // The "app" is busy and reads nothing until the server saw its
    // heartbeats (or gave up, which fails the test below).
    let _ = tokio::time::timeout(Duration::from_secs(12), done_rx).await;
    let mut got = 0;
    while got < BURST {
        expect(&mut c, "queued burst", |e| is_message(e, "burst")).await;
        got += 1;
    }
    drop(c);
    server.await.unwrap();
}

/// HELLO arrives (and heartbeats are acknowledged) but READY never does:
/// the client must not sit in "Connecting" forever; it starts a new session.
#[tokio::test]
async fn a_session_that_never_starts_is_retried() {
    let (l, url) = listen().await;
    let timeouts = Timeouts {
        handshake: Duration::from_secs(1),
        ..Timeouts::default()
    };
    let mut c = client(&url, timeouts);
    let server = tokio::spawn(async move {
        let (mut ws, _) = accept(&l).await;
        send(&mut ws, hello(45_000)).await;
        recv_op(&mut ws, 2).await;
        // No READY. The client gives up on this socket...
        let (mut ws2, uri) = accept(&l).await;
        assert!(!uri.starts_with("/resume"));
        send(&mut ws2, hello(45_000)).await;
        // ...and IDENTIFYs again rather than resuming nothing.
        let id = recv_op(&mut ws2, 2).await;
        assert_eq!(id["d"]["token"], TOKEN);
        send(&mut ws2, ready(1, "ws://unused")).await;
        drop(ws);
        let _ = tokio::time::timeout(STEP, ws2.next()).await;
    });
    expect(&mut c, "Connecting", |e| {
        matches!(e, Event::Connection(ConnectionState::Connecting))
    })
    .await;
    expect(&mut c, "Reconnecting", |e| {
        matches!(e, Event::Connection(ConnectionState::Reconnecting { .. }))
    })
    .await;
    expect(&mut c, "Connected", is_connected).await;
    expect(&mut c, "READY", |e| matches!(e, Event::Ready(_))).await;
    drop(c);
    server.await.unwrap();
}
