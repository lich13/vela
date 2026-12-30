//! The sockets of a session, the client's and the provider's: frames written
//! one at a time and heard until either side closes, and the frames of a turn
//! that are not handed on yet.
use crate::errors::code;
use bytes::Bytes;
use futures_util::{SinkExt, StreamExt};
use hyper::HeaderMap;
use std::time::Duration;
use tokio::{
    io::{AsyncRead, AsyncWrite},
    sync::{mpsc, oneshot, watch},
};
use yawc::{Frame, OpCode, Options, WebSocket};
pub(super) type Failure = (u16, &'static str);
/// This machine could not keep what the provider sent, or read it back.
const UNKEPT: Failure = (1011, code::STORE);
const MAX_MESSAGE: usize = 64 * 1024 * 1024;
pub(super) const KEEPALIVE: Duration = Duration::from_secs(20);
const HELD_MEMORY: usize = 2 * 1024 * 1024;
const HELD_LIMIT: u64 = 1024 * 1024 * 1024;

/// The frames of a turn not handed to the client yet. A turn is held until
/// its first output, which a few frames in memory are enough for; a provider
/// answering whole holds it to its end, and what memory is not given to goes
/// to a private file of the gateway's spool, each frame behind its length.
#[derive(Default)]
pub(super) struct Held {
    frames: Vec<Frame>,
    pub(super) bytes: usize,
    pub(super) spill: Option<(tempfile::NamedTempFile, tokio::fs::File, u64)>,
}
impl Held {
    pub(super) fn clear(&mut self) {
        *self = Self::default();
    }
    pub(super) async fn push(
        &mut self,
        frame: Frame,
        spool: &super::spool::Spool,
        whole: bool,
    ) -> Result<(), Failure> {
        use tokio::io::AsyncWriteExt;
        const TOO_LARGE: Failure = (1011, code::UPSTREAM_BODY);
        self.bytes = self.bytes.saturating_add(frame.payload().len());
        if self.spill.is_none() && (self.bytes > HELD_MEMORY || self.frames.len() >= 4096) {
            if !whole {
                return Err(TOO_LARGE);
            }
            let (file, writer) = spool.file().await.map_err(|_| UNKEPT)?;
            self.spill = Some((file, writer, 0));
        }
        let Some((_, writer, written)) = &mut self.spill else {
            self.frames.push(frame);
            return Ok(());
        };
        let payload = frame.payload();
        *written += payload.len() as u64 + 5;
        if *written > HELD_LIMIT {
            return Err(TOO_LARGE);
        }
        let mut head = [u8::from(frame.opcode() == OpCode::Binary); 5];
        head[1..].copy_from_slice(&(payload.len() as u32).to_be_bytes());
        writer.write_all(&head).await.map_err(|_| UNKEPT)?;
        writer.write_all(payload).await.map_err(|_| UNKEPT)
    }
    /// Hands everything held to `client`, in the order it came.
    pub(super) async fn send(&mut self, client: &Peer) -> Result<(), Failure> {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let held = std::mem::take(self);
        for frame in held.frames {
            client.send(frame).await?;
        }
        let Some((file, mut writer, written)) = held.spill else {
            return Ok(());
        };
        writer.flush().await.map_err(|_| UNKEPT)?;
        let mut reader = tokio::io::BufReader::new(tokio::fs::File::from_std(
            file.reopen().map_err(|_| UNKEPT)?,
        ));
        let mut read = 0;
        while read < written {
            let mut head = [0; 5];
            reader.read_exact(&mut head).await.map_err(|_| UNKEPT)?;
            let length = u32::from_be_bytes([head[1], head[2], head[3], head[4]]) as usize;
            let mut payload = vec![0; length];
            reader.read_exact(&mut payload).await.map_err(|_| UNKEPT)?;
            read += length as u64 + 5;
            client
                .send(if head[0] == 1 {
                    Frame::binary(payload)
                } else {
                    Frame::text(payload)
                })
                .await?;
        }
        Ok(())
    }
}

pub(super) fn options() -> Options {
    Options::default()
        .with_balanced_compression()
        .with_limits(MAX_MESSAGE, MAX_MESSAGE)
        .with_utf8()
}
struct Outgoing {
    frame: Frame,
    ack: oneshot::Sender<bool>,
}
pub(super) struct Peer {
    pub(super) incoming: mpsc::Receiver<Frame>,
    outgoing: mpsc::Sender<Outgoing>,
    pub(super) closed: watch::Receiver<bool>,
    tasks: Vec<tokio::task::JoinHandle<()>>,
    pub(super) activity: std::sync::Arc<super::wire_progress::Activity>,
    // Retain handshake headers for complete error diagnostics on reused turns.
    pub(super) response_identifiers: HeaderMap,
    /// Whose login an account provider's connection was opened as.
    pub(super) login: Option<String>,
    /// Set on the client's own socket: the errors sent on it are told to it
    /// in English.
    pub(super) audience: Option<super::english::Audience>,
}
impl Peer {
    pub(super) fn new<S: AsyncRead + AsyncWrite + Unpin + Send + 'static>(
        socket: WebSocket<S>,
        keepalive: Option<Duration>,
        activity: std::sync::Arc<super::wire_progress::Activity>,
        idle_seconds: u64,
    ) -> Self {
        activity.websocket();
        let (mut sink, mut stream) = socket.split();
        let (tx, incoming) = mpsc::channel(2);
        let (outgoing, mut rx) = mpsc::channel::<Outgoing>(1);
        let (closed_tx, closed) = watch::channel(false);
        let writer_closed = closed_tx.clone();
        let ping = Bytes::from(format!("vela:{}", uuid::Uuid::new_v4()));
        let pong = ping.clone();
        let reader = tokio::spawn(async move {
            while let Some(frame) = stream.next().await {
                // Consume only replies to our own heartbeat; arbitrary control
                // frames still pass through without touching the turn deadline.
                if frame.opcode() == OpCode::Pong && frame.payload() == &pong {
                    continue;
                }
                let close = frame.opcode() == OpCode::Close;
                if tx.send(frame).await.is_err() || close {
                    break;
                }
            }
            let _ = closed_tx.send(true);
        });
        let writer_activity = activity.clone();
        let writer = tokio::spawn(async move {
            let interval = keepalive.unwrap_or(KEEPALIVE);
            let heartbeat = tokio::time::sleep(interval);
            tokio::pin!(heartbeat);
            loop {
                let outgoing = tokio::select! {
                    outgoing = rx.recv() => outgoing,
                    () = &mut heartbeat, if keepalive.is_some() => {
                        if !matches!(super::wire_progress::writing(sink.send(Frame::ping(ping.clone())), &writer_activity, idle_seconds).await, Ok(Ok(()))) {
                            break;
                        }
                        heartbeat.as_mut().reset(tokio::time::Instant::now() + interval);
                        continue;
                    }
                };
                let Some(Outgoing { frame, ack }) = outgoing else {
                    break;
                };
                let ok = matches!(
                    super::wire_progress::writing(sink.send(frame), &writer_activity, idle_seconds)
                        .await,
                    Ok(Ok(()))
                );
                let _ = ack.send(ok);
                if !ok {
                    break;
                }
                if keepalive.is_some() {
                    heartbeat
                        .as_mut()
                        .reset(tokio::time::Instant::now() + interval);
                }
            }
            let _ = writer_closed.send(true);
        });
        Self {
            incoming,
            outgoing,
            closed,
            tasks: vec![reader, writer],
            activity,
            response_identifiers: HeaderMap::new(),
            login: None,
            audience: None,
        }
    }
    /// The frame as it is sent, of the kind it came as.
    fn told(&self, frame: Frame) -> Frame {
        let Some(audience) = &self.audience else {
            return frame;
        };
        match frame.opcode() {
            OpCode::Text => audience.message(frame.payload()).map(Frame::text),
            OpCode::Binary => audience.message(frame.payload()).map(Frame::binary),
            OpCode::Close => frame
                .close_code()
                .zip(frame.close_reason().ok().flatten())
                .and_then(|(code, reason)| Some(Frame::close(code, audience.reason(reason)?))),
            _ => None,
        }
        .unwrap_or(frame)
    }
    /// Every frame to the peer goes this way, the ones that close it too.
    pub(super) async fn send(&self, frame: Frame) -> Result<(), Failure> {
        let frame = self.told(frame);
        let closing = frame.opcode() == OpCode::Close;
        let mut closed = self.closed.clone();
        let sending = async {
            let (ack, rx) = oneshot::channel();
            self.outgoing
                .send(Outgoing { frame, ack })
                .await
                .map_err(|_| (1011, "connection closed"))?;
            if rx.await.unwrap_or(false) {
                Ok(())
            } else {
                Err((1011, "connection write failed"))
            }
        };
        // A close reply may still be written after the reader observes Close.
        // Other backpressured writes must stop as soon as the peer disconnects.
        if closing {
            return sending.await;
        }
        if *closed.borrow() {
            return Err((1011, "connection closed"));
        }
        tokio::select! {
            biased;
            result = sending => result,
            _ = closed.changed() => Err((1011, "connection closed")),
        }
    }
    pub(super) async fn close(&self, code: u16, reason: &str) {
        let _ = tokio::time::timeout(
            Duration::from_secs(2),
            self.send(Frame::close(code.into(), reason)),
        )
        .await;
    }
}
impl Drop for Peer {
    fn drop(&mut self) {
        for task in &self.tasks {
            task.abort();
        }
    }
}
pub(super) enum Upstream {
    Native(Peer),
    Disconnected,
}
pub(super) fn response_data_started(
    upstream: &Upstream,
    received: bool,
    since: tokio::time::Instant,
) -> bool {
    received
        || matches!(upstream, Upstream::Native(peer) if peer.activity.read_at().is_some_and(|at| at >= since))
}
pub(super) async fn next_upstream(upstream: &mut Upstream) -> Option<Result<Frame, Failure>> {
    match upstream {
        Upstream::Native(peer) => {
            if *peer.closed.borrow() && peer.incoming.is_empty() {
                return None;
            }
            tokio::select! {
                biased;
                frame = peer.incoming.recv() => frame.map(Ok),
                _ = peer.closed.changed() => None,
            }
        }
        Upstream::Disconnected => None,
    }
}
pub(super) async fn send_to_upstream(upstream: &mut Upstream, frame: Frame) -> Result<(), Failure> {
    match upstream {
        Upstream::Native(peer) => peer.send(frame).await,
        Upstream::Disconnected => Err((1011, "upstream is disconnected")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn a_turn_too_long_and_one_this_machine_cannot_keep_are_told_apart() {
        let dir = tempfile::tempdir().unwrap();
        let spool = super::super::spool::Spool::new(dir.path().join("missing"));
        let long = || Frame::text("x".repeat(HELD_MEMORY + 1));
        let turn = |whole| {
            let spool = &spool;
            async move { Held::default().push(long(), spool, whole).await }
        };
        assert_eq!(turn(false).await, Err((1011, code::UPSTREAM_BODY)));
        assert_eq!(turn(true).await, Err((1011, code::STORE)));
    }

    #[tokio::test]
    async fn keepalive_preserves_control_frames_and_does_not_leak_its_own_pong() {
        let (a, b) = tokio::io::duplex(4096);
        let peer = WebSocket::from_stream(a, yawc::Role::Server, Options::default()).unwrap();
        let mut peer = Peer::new(
            peer,
            Some(Duration::from_millis(20)),
            Default::default(),
            600,
        );
        let mut client = WebSocket::from_stream(b, yawc::Role::Client, Options::default()).unwrap();
        let ping = tokio::time::timeout(Duration::from_secs(1), client.next())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(ping.opcode(), OpCode::Ping);
        client
            .send(Frame::pong(ping.payload().clone()))
            .await
            .unwrap();
        client.send(Frame::pong("unrelated-control")).await.unwrap();
        let got = tokio::time::timeout(Duration::from_secs(1), peer.incoming.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(got.opcode(), OpCode::Pong);
        assert_eq!(got.payload().as_ref(), b"unrelated-control");
        // Data writes and heartbeat share one writer rather than racing sinks.
        peer.send(Frame::text("unchanged")).await.unwrap();
        loop {
            let got = client.next().await.unwrap();
            if got.opcode() == OpCode::Text {
                assert_eq!(got.payload().as_ref(), b"unchanged");
                break;
            }
        }
    }
}
