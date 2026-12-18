//! Proxy-side relay server: accepts agent control connections (register,
//! keepalive, session outcomes) and per-session data connections, and hands
//! the backup path a blocking reader over a session's raw byte stream.
//!
//! The reader carries the ChannelReader truncation rule across the network: a
//! data stream that ends without a clean `End { ok: true }` frame surfaces as
//! an I/O error, never as end-of-file, so the PBS uploader can never commit a
//! snapshot from a stream the agent did not finish.

use std::collections::HashMap;
use std::io::Read;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::Context;
use tokio::io::ReadHalf;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use super::proto::{read_frame, write_control, ControlMsg, Frame, RELAY_PROTO_VERSION};
use super::tls::ServerTls;

type TlsStream = tokio_rustls::server::TlsStream<TcpStream>;

/// How long a peer has to present its first frame (Register or Hello).
const FIRST_FRAME_TIMEOUT: Duration = Duration::from_secs(10);
/// How long the proxy waits for the agent's data connection after commanding
/// a session (covers the agent's dial + TLS + VDI device creation).
const DATA_CONN_TIMEOUT: Duration = Duration::from_secs(60);
/// Buffered data frames between the socket pump and the consuming reader.
const DATA_QUEUE: usize = 16;

/// A configured agent: its expected token.
#[derive(Debug, Clone)]
pub struct AgentAuth {
    pub name: String,
    pub token: String,
}

/// A connected agent, as reported to the GUI's relay-agents panel.
#[derive(Debug, Clone)]
pub struct AgentStatus {
    pub name: String,
    pub host: String,
    pub version: String,
    pub managed: bool,
}

/// A connected agent's server-side handle.
struct AgentConn {
    host: String,
    version: String,
    control: mpsc::Sender<ControlMsg>,
    managed: bool,
    cancel: CancellationToken,
}

/// A commanded session waiting for its data connection (or for the agent to
/// report that it could not start one).
struct SessionSlot {
    expected_token: String,
    deliver: oneshot::Sender<Result<TlsStream, String>>,
}

struct Shared {
    /// Configured agents: name -> expected token.
    tokens: Mutex<HashMap<String, String>>,
    /// Currently connected agents.
    agents: Mutex<HashMap<String, AgentConn>>,
    /// Sessions whose data connection has not arrived yet.
    sessions: Mutex<HashMap<String, SessionSlot>>,
}

/// The relay listener and registry. Cheap to clone; all state is shared.
#[derive(Clone)]
pub struct RelayServer {
    shared: Arc<Shared>,
}

/// The engine's relay server, when this install is configured as a proxy.
/// Set once at startup; the SQL backup path resolves relay-bound connections
/// through it.
static GLOBAL: std::sync::OnceLock<RelayServer> = std::sync::OnceLock::new();

/// Publish the running relay server for the backup path.
pub fn set_global(server: RelayServer) {
    let _ = GLOBAL.set(server);
}

/// The running relay server, if this install is a relay proxy.
pub fn global() -> Option<&'static RelayServer> {
    GLOBAL.get()
}

impl RelayServer {
    pub async fn stage(
        &self,
        agent: &str,
        action: super::proto::StageAction,
        file: &str,
    ) -> anyhow::Result<(serde_json::Value, Option<RelayRead>)> {
        use super::proto::StageAction;
        let file = file.to_string();
        let mut stream = self
            .open_session(agent, move |session_id| ControlMsg::Stage {
                session_id,
                action,
                file,
            })
            .await?;
        let info = match tokio::time::timeout(Duration::from_secs(3600), read_frame(&mut stream))
            .await??
        {
            Some(Frame::Control(ControlMsg::StageInfo {
                sql_root,
                free_bytes,
                bytes,
                sha256,
            })) => {
                serde_json::json!({"sql_root":sql_root,"free_bytes":free_bytes,"bytes":bytes,"sha256":sha256})
            }
            Some(Frame::Control(ControlMsg::End { error, .. })) => {
                anyhow::bail!("Relay staging failed: {}", error.unwrap_or_default())
            }
            _ => anyhow::bail!("Relay staging response was missing or incompatible"),
        };
        if action == StageAction::Read {
            let (tx, rx) = mpsc::channel(DATA_QUEUE);
            let (done_tx, done) = std::sync::mpsc::channel();
            tokio::spawn(pump_data(stream, tx, done_tx));
            Ok((
                info,
                Some(RelayRead {
                    rx,
                    done,
                    buf: vec![],
                    pos: 0,
                    verdict: None,
                }),
            ))
        } else {
            anyhow::ensure!(
                matches!(
                    tokio::time::timeout(Duration::from_secs(30), read_frame(&mut stream))
                        .await??,
                    Some(Frame::Control(ControlMsg::End { ok: true, .. }))
                ),
                "Relay staging did not complete cleanly"
            );
            Ok((info, None))
        }
    }
    pub fn new(agents: Vec<AgentAuth>) -> Self {
        Self {
            shared: Arc::new(Shared {
                tokens: Mutex::new(agents.into_iter().map(|a| (a.name, a.token)).collect()),
                agents: Mutex::new(HashMap::new()),
                sessions: Mutex::new(HashMap::new()),
            }),
        }
    }

    /// The currently connected agents (the GUI's relay-agents panel).
    pub fn agents(&self) -> Vec<AgentStatus> {
        self.shared
            .agents
            .lock()
            .unwrap()
            .iter()
            .map(|(name, a)| AgentStatus {
                name: name.clone(),
                host: a.host.clone(),
                version: a.version.clone(),
                managed: a.managed,
            })
            .collect()
    }

    pub fn add_credential(&self, name: String, token: String) -> anyhow::Result<()> {
        let mut tokens = self.shared.tokens.lock().unwrap();
        anyhow::ensure!(
            !tokens.keys().any(|n| n.eq_ignore_ascii_case(&name)),
            "Service is already enrolled"
        );
        tokens.insert(name, token);
        Ok(())
    }
    pub fn has_credential(&self, name: &str) -> bool {
        self.shared
            .tokens
            .lock()
            .unwrap()
            .keys()
            .any(|n| n.eq_ignore_ascii_case(name))
    }

    pub fn remove_credential(&self, name: &str) -> anyhow::Result<()> {
        let mut tokens = self.shared.tokens.lock().unwrap();
        if let Some(token) = tokens.get(name) {
            anyhow::ensure!(
                !self
                    .shared
                    .sessions
                    .lock()
                    .unwrap()
                    .values()
                    .any(|s| &s.expected_token == token),
                "Wait for active service transfers before unlinking"
            );
        }
        tokens.remove(name);
        if let Some(agent) = self.shared.agents.lock().unwrap().remove(name) {
            agent.cancel.cancel();
        }
        Ok(())
    }

    pub async fn manage(
        &self,
        agent: &str,
        action: super::proto::ManagedAction,
    ) -> anyhow::Result<serde_json::Value> {
        anyhow::ensure!(
            self.shared
                .agents
                .lock()
                .unwrap()
                .get(agent)
                .is_some_and(|a| a.managed),
            "Service is offline or needs the service-only package for remote configuration"
        );
        let mut stream = self
            .open_session(agent, |session_id| ControlMsg::Manage {
                session_id,
                action,
            })
            .await?;
        tokio::time::timeout(Duration::from_secs(40), async {
            let view = match read_frame(&mut stream).await? {
                Some(Frame::Control(ControlMsg::ManagedInfo { view })) => view,
                Some(Frame::Control(ControlMsg::End { error, .. })) => anyhow::bail!(
                    "{}",
                    error.unwrap_or_else(|| "Service configuration failed".into())
                ),
                _ => anyhow::bail!("Invalid service configuration response"),
            };
            anyhow::ensure!(
                matches!(
                    read_frame(&mut stream).await?,
                    Some(Frame::Control(ControlMsg::End { ok: true, .. }))
                ),
                "Incomplete service configuration response"
            );
            Ok(view)
        })
        .await
        .context("Service configuration timed out")?
    }

    /// Accept relay connections until `shutdown` trips.
    pub async fn run(&self, listener: TcpListener, tls: ServerTls, shutdown: CancellationToken) {
        loop {
            let (tcp, peer) = tokio::select! {
                r = listener.accept() => match r {
                    Ok(c) => c,
                    Err(e) => {
                        tracing::warn!("relay accept failed: {e}");
                        continue;
                    }
                },
                _ = shutdown.cancelled() => return,
            };
            let acceptor = tls.acceptor.clone();
            let shared = self.shared.clone();
            tokio::spawn(async move {
                let stream = match acceptor.accept(tcp).await {
                    Ok(s) => s,
                    Err(e) => {
                        tracing::debug!("relay TLS handshake from {peer} failed: {e}");
                        return;
                    }
                };
                if let Err(e) = handle_conn(shared, stream).await {
                    tracing::debug!("relay connection from {peer} ended: {e:#}");
                }
            });
        }
    }

    /// Start a backup device session on `agent` and return a blocking reader
    /// over its byte stream (feed it to the PBS uploader). The caller issues
    /// the BACKUP statement itself once this returns; `set_name` is the VDI
    /// device set the statement must name.
    #[cfg(test)]
    pub async fn backup_stream(
        &self,
        agent: &str,
        instance: Option<String>,
        set_name: &str,
    ) -> anyhow::Result<RelayRead> {
        let start = |session_id: String| ControlMsg::StartBackup {
            session_id,
            instance,
            set_name: set_name.to_string(),
        };
        let stream = self.open_session(agent, start).await?;

        // Pump frames into a bounded channel (network backpressure) and keep
        // the verdict on a separate channel, exactly like the local VDI path.
        let (data_tx, data_rx) = mpsc::channel::<Vec<u8>>(DATA_QUEUE);
        let (done_tx, done_rx) = std::sync::mpsc::channel::<bool>();
        tokio::spawn(pump_data(stream, data_tx, done_tx));
        Ok(RelayRead {
            rx: data_rx,
            done: done_rx,
            buf: Vec::new(),
            pos: 0,
            verdict: None,
        })
    }

    /// Start a restore device session on `agent`. Returns a sender to push the
    /// backup image (streamed from PBS) toward the agent's device, and a handle
    /// for the socket writer. Drop the sender when the whole image is pushed:
    /// that ends the stream (the writer sends the End frame), and the agent's
    /// device sees end of input. The caller issues RESTORE over TDS; await the
    /// handle after dropping the sender to flush the final frames.
    ///
    /// Only the Windows restore path (and the loopback test) drives this; off
    /// Windows the non-test build never reaches it.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub async fn restore_stream(
        &self,
        agent: &str,
        instance: Option<String>,
        set_name: &str,
    ) -> anyhow::Result<(mpsc::Sender<Vec<u8>>, tokio::task::JoinHandle<()>)> {
        let start = |session_id: String| ControlMsg::StartRestore {
            session_id,
            instance,
            set_name: set_name.to_string(),
        };
        let stream = self.open_session(agent, start).await?;

        // The proxy is the producer here (reverse of backup): push image bytes
        // as Data frames, then End when the sender drops. A bounded channel
        // gives the PBS download network backpressure.
        let (tx, rx) = mpsc::channel::<Vec<u8>>(DATA_QUEUE);
        let writer = tokio::spawn(push_data(stream, rx));
        Ok((tx, writer))
    }

    /// Command a device session on `agent` and wait for the matching data
    /// connection the agent dials back. Shared by backup and restore; only the
    /// command (`make_start`) and the direction of the data connection differ.
    async fn open_session(
        &self,
        agent: &str,
        make_start: impl FnOnce(String) -> ControlMsg,
    ) -> anyhow::Result<TlsStream> {
        let control = {
            let agents = self.shared.agents.lock().unwrap();
            agents
                .get(agent)
                .map(|a| a.control.clone())
                .with_context(|| format!("relay agent '{agent}' is not connected"))?
        };
        let expected_token = self
            .shared
            .tokens
            .lock()
            .unwrap()
            .get(agent)
            .cloned()
            .with_context(|| format!("relay agent '{agent}' is not configured"))?;

        let session_id = Uuid::new_v4().to_string();
        let (deliver, arrival) = oneshot::channel();
        self.shared.sessions.lock().unwrap().insert(
            session_id.clone(),
            SessionSlot {
                expected_token,
                deliver,
            },
        );

        if control.send(make_start(session_id.clone())).await.is_err() {
            self.shared.sessions.lock().unwrap().remove(&session_id);
            anyhow::bail!("relay agent '{agent}' disconnected");
        }

        match tokio::time::timeout(DATA_CONN_TIMEOUT, arrival).await {
            Ok(Ok(Ok(stream))) => Ok(stream),
            // The agent reported the session dead before opening a data
            // connection (e.g. VDI device creation failed).
            Ok(Ok(Err(error))) => {
                self.shared.sessions.lock().unwrap().remove(&session_id);
                anyhow::bail!("relay agent '{agent}' could not start the session: {error}");
            }
            _ => {
                self.shared.sessions.lock().unwrap().remove(&session_id);
                anyhow::bail!(
                    "relay agent '{agent}' did not open a data connection within {}s",
                    DATA_CONN_TIMEOUT.as_secs()
                );
            }
        }
    }
}

/// Read a session's data connection, forwarding payloads until `End` (whose
/// verdict goes to `done`) or a broken stream (drop `done` unfired = failure).
async fn pump_data(
    stream: TlsStream,
    data_tx: mpsc::Sender<Vec<u8>>,
    done_tx: std::sync::mpsc::Sender<bool>,
) {
    let (mut rd, _wr) = tokio::io::split(stream);
    loop {
        match read_frame(&mut rd).await {
            Ok(Some(Frame::Data(bytes))) => {
                if data_tx.send(bytes).await.is_err() {
                    return; // consumer stopped (upload failed/cancelled)
                }
            }
            Ok(Some(Frame::Control(ControlMsg::End { ok, error }))) => {
                if let Some(error) = error {
                    tracing::warn!("relay data stream ended with an error: {error}");
                }
                let _ = done_tx.send(ok);
                // Returning drops the stream: the FIN tells the agent it can
                // stop draining and close its side.
                return;
            }
            // Unexpected frame, EOF without End, or a transport error: the
            // dropped `done_tx` marks the stream truncated.
            Ok(Some(f)) => {
                tracing::warn!("relay data stream: unexpected frame {f:?}");
                return;
            }
            Ok(None) => {
                tracing::warn!("relay data stream closed without an End frame");
                return;
            }
            Err(e) => {
                tracing::warn!("relay data stream read failed: {e}");
                return;
            }
        }
    }
}

/// Write a restore session's data connection: send each image chunk from `rx`
/// as a Data frame, then an `End { ok: true }` once the producer drops `rx`
/// (the whole image was pushed). A send error means the agent went away; the
/// RESTORE statement then reports the real failure.
#[cfg_attr(not(windows), allow(dead_code))]
async fn push_data(stream: TlsStream, mut rx: mpsc::Receiver<Vec<u8>>) {
    let (mut rd, mut wr) = tokio::io::split(stream);
    while let Some(chunk) = rx.recv().await {
        if super::proto::write_data(&mut wr, &chunk).await.is_err() {
            return;
        }
    }
    // Producer finished: tell the agent the image is complete.
    let _ = super::proto::write_control(
        &mut wr,
        &ControlMsg::End {
            ok: true,
            error: None,
        },
    )
    .await;
    // Drain until the agent closes, so the End frame flushes before FIN (the
    // agent never writes on a restore data connection past its Hello). The
    // frame writer already flushed the End frame.
    use tokio::io::AsyncReadExt;
    let mut sink = [0u8; 256];
    let _ = tokio::time::timeout(Duration::from_secs(10), async {
        while matches!(rd.read(&mut sink).await, Ok(n) if n > 0) {}
    })
    .await;
}

/// Blocking reader over a relay data stream, for the PBS uploader. End of
/// stream is reported only after a clean `End { ok: true }`; anything else is
/// an error, so a truncated stream can never commit (ChannelReader's rule).
pub struct RelayRead {
    rx: mpsc::Receiver<Vec<u8>>,
    done: std::sync::mpsc::Receiver<bool>,
    buf: Vec<u8>,
    pos: usize,
    verdict: Option<bool>,
}

impl Read for RelayRead {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        while self.pos >= self.buf.len() {
            match self.rx.blocking_recv() {
                Some(next) => {
                    self.buf = next;
                    self.pos = 0;
                }
                None => {
                    let ok = match self.verdict {
                        Some(v) => v,
                        None => {
                            let v = self.done.recv().unwrap_or(false);
                            self.verdict = Some(v);
                            v
                        }
                    };
                    if ok {
                        return Ok(0);
                    }
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::UnexpectedEof,
                        "the relay data stream did not complete; refusing to treat a \
                         truncated backup as whole",
                    ));
                }
            }
        }
        let n = (self.buf.len() - self.pos).min(out.len());
        out[..n].copy_from_slice(&self.buf[self.pos..self.pos + n]);
        self.pos += n;
        Ok(n)
    }
}

/// Classify and serve one inbound connection by its first frame.
async fn handle_conn(shared: Arc<Shared>, stream: TlsStream) -> anyhow::Result<()> {
    let mut stream = stream;
    let first = tokio::time::timeout(FIRST_FRAME_TIMEOUT, read_frame(&mut stream))
        .await
        .context("timed out waiting for the first frame")??
        .context("connection closed before the first frame")?;
    match first {
        Frame::Control(ControlMsg::Register {
            agent_name,
            host,
            token,
            version,
            proto,
            managed,
        }) => {
            serve_control(
                shared, stream, agent_name, host, token, version, proto, managed,
            )
            .await
        }
        Frame::Control(ControlMsg::Hello { session_id, token }) => {
            let slot = shared.sessions.lock().unwrap().remove(&session_id);
            match slot {
                Some(slot) if slot.expected_token == token => {
                    // Hand the socket to the waiting backup_stream call.
                    let _ = slot.deliver.send(Ok(stream));
                    Ok(())
                }
                Some(_) => anyhow::bail!("data connection for session {session_id}: bad token"),
                None => anyhow::bail!("data connection for unknown session {session_id}"),
            }
        }
        other => anyhow::bail!("unexpected first frame: {other:?}"),
    }
}

/// Serve a registered agent's control connection until it drops.
#[allow(clippy::too_many_arguments)]
async fn serve_control(
    shared: Arc<Shared>,
    stream: TlsStream,
    agent_name: String,
    host: String,
    token: String,
    version: String,
    proto: u32,
    managed: bool,
) -> anyhow::Result<()> {
    let (mut rd, mut wr) = tokio::io::split(stream);

    let refusal = if proto != RELAY_PROTO_VERSION {
        Some(format!(
            "protocol mismatch: agent speaks v{proto}, this proxy v{RELAY_PROTO_VERSION} \
             (update the older side)"
        ))
    } else {
        match shared.tokens.lock().unwrap().get(&agent_name) {
            Some(expected) if *expected == token => None,
            Some(_) => Some("bad token".to_string()),
            None => Some(format!(
                "agent '{agent_name}' is not configured on this proxy"
            )),
        }
    };
    if let Some(message) = refusal {
        write_control(
            &mut wr,
            &ControlMsg::Registered {
                ok: false,
                message: message.clone(),
            },
        )
        .await?;
        anyhow::bail!("refused agent '{agent_name}': {message}");
    }
    write_control(
        &mut wr,
        &ControlMsg::Registered {
            ok: true,
            message: "welcome".to_string(),
        },
    )
    .await?;

    // Session-start commands (from backup_stream) and Pings funnel through a
    // channel to this connection's writer task.
    let (ctl_tx, mut ctl_rx) = mpsc::channel::<ControlMsg>(16);
    let this_conn = ctl_tx.clone();
    let cancel = CancellationToken::new();
    {
        let tokens = shared.tokens.lock().unwrap();
        anyhow::ensure!(
            tokens.get(&agent_name) == Some(&token),
            "Service enrollment was revoked during registration"
        );
        shared.agents.lock().unwrap().insert(
            agent_name.clone(),
            AgentConn {
                host,
                version,
                control: ctl_tx,
                managed,
                cancel: cancel.clone(),
            },
        );
    }
    tracing::info!("relay agent '{agent_name}' connected");

    let writer = tokio::spawn(async move {
        while let Some(msg) = ctl_rx.recv().await {
            if write_control(&mut wr, &msg).await.is_err() {
                break;
            }
        }
    });

    let result =
        tokio::select! {r=read_control_loop(&shared, &mut rd)=>r, _=cancel.cancelled()=>Ok(())};

    // Only deregister if the registry still points at this connection (a
    // reconnect may already have replaced the entry with a fresh one).
    let mut agents = shared.agents.lock().unwrap();
    if agents
        .get(&agent_name)
        .is_some_and(|a| a.control.same_channel(&this_conn))
    {
        agents.remove(&agent_name);
    }
    drop(agents);
    writer.abort();
    tracing::info!("relay agent '{agent_name}' disconnected");
    result
}

/// Consume an agent's control frames (session outcomes, keepalive replies).
async fn read_control_loop(shared: &Shared, rd: &mut ReadHalf<TlsStream>) -> anyhow::Result<()> {
    loop {
        match read_frame(rd).await? {
            Some(Frame::Control(ControlMsg::SessionDone {
                session_id,
                ok,
                error,
                bytes,
            })) => {
                // Normally informational (the data stream's End frame is
                // authoritative for truncation), but a failure for a session
                // still waiting on its data connection means that connection
                // is never coming: fail the waiter now instead of letting it
                // run into the timeout.
                if ok {
                    tracing::debug!("relay session {session_id} finished: {bytes} bytes");
                } else {
                    let message = error.unwrap_or_else(|| "unknown error".to_string());
                    tracing::warn!("relay session {session_id} failed on the agent: {message}");
                    if let Some(slot) = shared.sessions.lock().unwrap().remove(&session_id) {
                        let _ = slot.deliver.send(Err(message));
                    }
                }
            }
            Some(Frame::Control(ControlMsg::Pong)) => {}
            Some(other) => anyhow::bail!("unexpected frame from the agent: {other:?}"),
            None => return Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::relay::agent::{run_agent, AgentConfig, DeviceRunner};

    /// A fake device: emits a deterministic byte pattern for backup, or fails
    /// mid-stream or before the device set is created; for restore it drains the
    /// image bytes into `restored` so a test can check what arrived.
    struct FakeDevice {
        chunks: usize,
        fail_after: Option<usize>,
        fail_ready: bool,
        restored: std::sync::Arc<Mutex<Vec<u8>>>,
    }

    impl FakeDevice {
        fn backup(chunks: usize) -> Self {
            Self {
                chunks,
                fail_after: None,
                fail_ready: false,
                restored: Default::default(),
            }
        }
    }

    impl DeviceRunner for FakeDevice {
        fn run_backup(
            &self,
            _instance: Option<&str>,
            set_name: &str,
            ready: tokio::sync::oneshot::Sender<anyhow::Result<()>>,
            tx: mpsc::Sender<Vec<u8>>,
            _cancel: &CancellationToken,
        ) -> anyhow::Result<u64> {
            if self.fail_ready {
                let _ = ready.send(Err(anyhow::anyhow!("no such instance")));
                anyhow::bail!("no such instance");
            }
            let _ = ready.send(Ok(()));
            let mut total = 0u64;
            for i in 0..self.chunks {
                if self.fail_after == Some(i) {
                    anyhow::bail!("device exploded mid-stream");
                }
                let buf = vec![(i % 251) as u8; 8192];
                total += buf.len() as u64;
                if tx.blocking_send(buf).is_err() {
                    anyhow::bail!("proxy stopped consuming");
                }
            }
            // The set name reaching the device intact is part of the contract.
            assert!(
                set_name.starts_with("set-"),
                "unexpected set name {set_name}"
            );
            Ok(total)
        }

        fn run_restore(
            &self,
            _instance: Option<&str>,
            _set_name: &str,
            ready: tokio::sync::oneshot::Sender<anyhow::Result<()>>,
            mut rx: mpsc::Receiver<Vec<u8>>,
            _cancel: &CancellationToken,
        ) -> anyhow::Result<u64> {
            let _ = ready.send(Ok(()));
            let mut total = 0u64;
            while let Some(buf) = rx.blocking_recv() {
                total += buf.len() as u64;
                self.restored.lock().unwrap().extend_from_slice(&buf);
            }
            Ok(total)
        }
    }

    /// Bring up a real server + agent pair over pinned TLS on loopback.
    async fn start_pair(
        agents: Vec<AgentAuth>,
        agent_cfg_token: &str,
        runner: Arc<dyn DeviceRunner>,
    ) -> (RelayServer, CancellationToken) {
        let dir = std::env::temp_dir().join(format!(
            "pbsgui-relay-pair-{}-{}",
            std::process::id(),
            Uuid::new_v4()
        ));
        let tls = crate::relay::tls::server_tls(&dir).unwrap();
        let fingerprint = tls.fingerprint.clone();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = RelayServer::new(agents);
        let shutdown = CancellationToken::new();
        tokio::spawn({
            let server = server.clone();
            let shutdown = shutdown.clone();
            async move { server.run(listener, tls, shutdown).await }
        });
        tokio::spawn(run_agent(
            AgentConfig {
                proxy_addr: addr.to_string(),
                proxy_fingerprint: fingerprint,
                agent_name: "a1".into(),
                token: agent_cfg_token.into(),
            },
            runner,
            shutdown.clone(),
        ));
        (server, shutdown)
    }

    async fn wait_for_agent(server: &RelayServer) -> bool {
        for _ in 0..100 {
            if !server.agents().is_empty() {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        false
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn unlink_revokes_connected_service_without_affecting_other_credentials() {
        let (server, shutdown) = start_pair(
            vec![AgentAuth {
                name: "a1".into(),
                token: "tok".into(),
            }],
            "tok",
            Arc::new(FakeDevice::backup(1)),
        )
        .await;
        assert!(wait_for_agent(&server).await);
        assert!(server
            .add_credential("A1".into(), "replacement".into())
            .is_err());
        server
            .add_credential("other".into(), "other-token".into())
            .unwrap();
        server.remove_credential("a1").unwrap();
        assert!(!server.has_credential("a1"));
        assert!(server.has_credential("OTHER"));
        assert!(server.agents().is_empty());
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(server.agents().is_empty(), "revoked service reconnected");
        shutdown.cancel();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn backup_stream_relays_all_bytes() {
        let auth = vec![AgentAuth {
            name: "a1".into(),
            token: "tok".into(),
        }];
        let device = Arc::new(FakeDevice::backup(40));
        let (server, shutdown) = start_pair(auth, "tok", device).await;
        assert!(wait_for_agent(&server).await, "agent never registered");

        let reader = server.backup_stream("a1", None, "set-1").await.unwrap();
        let bytes = tokio::task::spawn_blocking(move || {
            let mut reader = reader;
            let mut out = Vec::new();
            reader.read_to_end(&mut out).map(|_| out)
        })
        .await
        .unwrap()
        .unwrap();
        assert_eq!(bytes.len(), 40 * 8192);
        // Spot-check the pattern survived the trip.
        assert!(bytes[..8192].iter().all(|b| *b == 0));
        assert!(bytes[8192..16384].iter().all(|b| *b == 1));
        shutdown.cancel();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_failing_device_truncates_the_stream() {
        let auth = vec![AgentAuth {
            name: "a1".into(),
            token: "tok".into(),
        }];
        let device = Arc::new(FakeDevice {
            fail_after: Some(4),
            ..FakeDevice::backup(10)
        });
        let (server, shutdown) = start_pair(auth, "tok", device).await;
        assert!(wait_for_agent(&server).await, "agent never registered");

        let reader = server.backup_stream("a1", None, "set-2").await.unwrap();
        let err = tokio::task::spawn_blocking(move || {
            let mut reader = reader;
            let mut out = Vec::new();
            reader.read_to_end(&mut out).map(|_| out.len())
        })
        .await
        .unwrap()
        .unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::UnexpectedEof);
        shutdown.cancel();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_device_that_cannot_start_fails_the_session_fast() {
        let auth = vec![AgentAuth {
            name: "a1".into(),
            token: "tok".into(),
        }];
        let device = Arc::new(FakeDevice {
            fail_ready: true,
            ..FakeDevice::backup(0)
        });
        let (server, shutdown) = start_pair(auth, "tok", device).await;
        assert!(wait_for_agent(&server).await, "agent never registered");

        // The agent reports SessionDone before any data connection exists;
        // the waiter must fail promptly with the agent's error, not sit in
        // the data-connection timeout.
        let started = std::time::Instant::now();
        let err = match server.backup_stream("a1", None, "set-4").await {
            Err(e) => e.to_string(),
            Ok(_) => panic!("expected the session to fail"),
        };
        assert!(err.contains("no such instance"), "unexpected error: {err}");
        assert!(started.elapsed() < Duration::from_secs(10));
        shutdown.cancel();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_wrong_token_is_refused() {
        let auth = vec![AgentAuth {
            name: "a1".into(),
            token: "tok".into(),
        }];
        let device = Arc::new(FakeDevice::backup(1));
        let (server, shutdown) = start_pair(auth, "WRONG", device).await;
        // The agent retries with backoff but must never appear registered.
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(server.agents().is_empty());
        // And a session against an unconnected agent fails fast.
        assert!(server.backup_stream("a1", None, "set-3").await.is_err());
        shutdown.cancel();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn restore_stream_delivers_the_image_to_the_agent() {
        let auth = vec![AgentAuth {
            name: "a1".into(),
            token: "tok".into(),
        }];
        let device = Arc::new(FakeDevice::backup(0));
        let restored = device.restored.clone();
        let (server, shutdown) = start_pair(auth, "tok", device).await;
        assert!(wait_for_agent(&server).await, "agent never registered");

        // Push an image toward the agent's (fake) restore device, then finish.
        let (tx, writer) = server.restore_stream("a1", None, "set-r").await.unwrap();
        let image: Vec<u8> = (0..50_000u32).map(|i| (i % 256) as u8).collect();
        for part in image.chunks(4096) {
            tx.send(part.to_vec()).await.unwrap();
        }
        drop(tx); // end of image: the writer sends End, the device sees EOF
        writer.await.unwrap();

        // The device received exactly the bytes pushed, in order.
        for _ in 0..100 {
            if restored.lock().unwrap().len() == image.len() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(*restored.lock().unwrap(), image);
        shutdown.cancel();
    }
}
