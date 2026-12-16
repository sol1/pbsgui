//! A real TDS prelogin/TLS peer; application login bytes are only observed, never executed.
use super::*;
use std::{
    io,
    pin::Pin,
    sync::atomic::{AtomicBool, Ordering},
    task::{ready, Context as TaskContext, Poll},
};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf};

struct HandshakeIo {
    tcp: tokio::net::TcpStream,
    framed: Arc<AtomicBool>,
    header: [u8; 8],
    header_have: usize,
    input: Vec<u8>,
    received: usize,
    consumed: usize,
    input_ready: bool,
    output: Vec<u8>,
    written: usize,
}
impl HandshakeIo {
    fn new(tcp: tokio::net::TcpStream, framed: Arc<AtomicBool>) -> Self {
        Self {
            tcp,
            framed,
            header: [0; 8],
            header_have: 0,
            input: Vec::new(),
            received: 0,
            consumed: 0,
            input_ready: false,
            output: Vec::new(),
            written: 0,
        }
    }
    fn drain(&mut self, cx: &mut TaskContext<'_>) -> Poll<io::Result<()>> {
        while self.written < self.output.len() {
            let count =
                ready!(Pin::new(&mut self.tcp).poll_write(cx, &self.output[self.written..]))?;
            if count == 0 {
                return Poll::Ready(Err(io::ErrorKind::WriteZero.into()));
            }
            self.written += count;
        }
        self.output.clear();
        self.written = 0;
        Poll::Ready(Ok(()))
    }
}
impl AsyncRead for HandshakeIo {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut TaskContext<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        if buffer.remaining() == 0 {
            return Poll::Ready(Ok(()));
        }
        loop {
            if this.input_ready {
                let count = (this.input.len() - this.consumed).min(buffer.remaining());
                buffer.put_slice(&this.input[this.consumed..this.consumed + count]);
                this.consumed += count;
                if this.consumed == this.input.len() {
                    this.input.clear();
                    this.received = 0;
                    this.consumed = 0;
                    this.header_have = 0;
                    this.input_ready = false;
                }
                return Poll::Ready(Ok(()));
            }
            if !this.framed.load(Ordering::SeqCst) {
                return Pin::new(&mut this.tcp).poll_read(cx, buffer);
            }
            while this.header_have < 8 {
                let mut next = ReadBuf::new(&mut this.header[this.header_have..]);
                ready!(Pin::new(&mut this.tcp).poll_read(cx, &mut next))?;
                let count = next.filled().len();
                if count == 0 {
                    return if this.header_have == 0 {
                        Poll::Ready(Ok(()))
                    } else {
                        Poll::Ready(Err(io::ErrorKind::UnexpectedEof.into()))
                    };
                }
                this.header_have += count;
            }
            let length = u16::from_be_bytes([this.header[2], this.header[3]]) as usize;
            if length <= 8 || ![4, 18].contains(&this.header[0]) {
                return Poll::Ready(Err(io::ErrorKind::InvalidData.into()));
            }
            if this.input.is_empty() {
                this.input.resize(length - 8, 0);
            }
            while this.received < this.input.len() {
                let mut next = ReadBuf::new(&mut this.input[this.received..]);
                ready!(Pin::new(&mut this.tcp).poll_read(cx, &mut next))?;
                let count = next.filled().len();
                if count == 0 {
                    return Poll::Ready(Err(io::ErrorKind::UnexpectedEof.into()));
                }
                this.received += count;
            }
            this.input_ready = true;
        }
    }
}
impl AsyncWrite for HandshakeIo {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut TaskContext<'_>,
        buffer: &[u8],
    ) -> Poll<io::Result<usize>> {
        let this = self.get_mut();
        ready!(this.drain(cx))?;
        if !this.framed.load(Ordering::SeqCst) {
            return Pin::new(&mut this.tcp).poll_write(cx, buffer);
        }
        if buffer.is_empty() {
            return Poll::Ready(Ok(0));
        }
        let count = buffer.len().min(65527);
        let length = ((count + 8) as u16).to_be_bytes();
        this.output
            .extend_from_slice(&[18, 1, length[0], length[1], 0, 0, 1, 0]);
        this.output.extend_from_slice(&buffer[..count]);
        // Buffered-write semantics: flush drains the complete TDS frame.
        Poll::Ready(Ok(count))
    }
    fn poll_flush(self: Pin<&mut Self>, cx: &mut TaskContext<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        ready!(this.drain(cx))?;
        Pin::new(&mut this.tcp).poll_flush(cx)
    }
    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut TaskContext<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        ready!(this.drain(cx))?;
        ready!(Pin::new(&mut this.tcp).poll_flush(cx))?;
        Pin::new(&mut this.tcp).poll_shutdown(cx)
    }
}

struct SqlPeer {
    port: u16,
    der: Vec<u8>,
    task: tokio::task::JoinHandle<bool>,
}
impl Drop for SqlPeer {
    fn drop(&mut self) {
        self.task.abort();
    }
}
impl SqlPeer {
    async fn start() -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let (config, der) = crate::test_tls::identity();
        let task = tokio::spawn(async move {
            tokio::time::timeout(std::time::Duration::from_secs(5), async {
                let (mut tcp, _) = listener.accept().await.unwrap();
                let mut header = [0; 8];
                tcp.read_exact(&mut header).await.unwrap();
                assert_eq!(header[0], 18, "expected TDS prelogin");
                let length = u16::from_be_bytes([header[2], header[3]]) as usize;
                assert!(length > 8);
                let mut payload = vec![0; length - 8];
                tcp.read_exact(&mut payload).await.unwrap();
                // Echo valid prelogin options, including encryption, as the server response.
                header[0] = 4;
                header[1] = 1;
                tcp.write_all(&header).await.unwrap();
                tcp.write_all(&payload).await.unwrap();
                tcp.flush().await.unwrap();
                let framed = Arc::new(AtomicBool::new(true));
                let transport = HandshakeIo::new(tcp, framed.clone());
                let Ok(mut tls) = tokio_rustls::TlsAcceptor::from(config)
                    .accept(transport)
                    .await
                else {
                    return false;
                };
                tls.flush().await.unwrap();
                framed.store(false, Ordering::SeqCst);
                let mut login = [0; 4096];
                matches!(tls.read(&mut login).await,Ok(count) if count>0 && login[0]==16)
            })
            .await
            .unwrap_or(false)
        });
        Self { port, der, task }
    }
    async fn login_seen(&mut self) -> bool {
        (&mut self.task).await.unwrap()
    }
}

#[tokio::test]
async fn preview_reads_an_expired_untrusted_mismatched_certificate_without_login() {
    let mut peer = SqlPeer::start().await;
    let certificate = preview("127.0.0.1", Some(peer.port)).await.unwrap();
    assert_eq!(certificate.sha256, fingerprint(&peer.der));
    assert!(certificate.not_after.contains("2020"));
    assert!(
        !peer.login_seen().await,
        "certificate preview must stop before LOGIN7"
    );
}

#[tokio::test]
async fn accepted_pin_allows_login_but_default_and_changed_pins_stop_before_credentials() {
    let auth = pbsgui_ipc::SqlAuth::SqlLogin {
        username: "fixture-user-not-real".into(),
    };
    let mut peer = SqlPeer::start().await;
    let accepted = SqlCertificateTrust {
        sha256: fingerprint(&peer.der),
    };
    // The fixture closes after observing LOGIN7 instead of running SQL Server.
    assert!(crate::sql::probe::connect(
        "127.0.0.1",
        Some(peer.port),
        &auth,
        Some("fixture-password-not-real"),
        Some(&accepted)
    )
    .await
    .is_err());
    assert!(
        peer.login_seen().await,
        "explicit pin must permit login despite invalid CA/name/dates"
    );
    let mut peer = SqlPeer::start().await;
    assert!(crate::sql::probe::connect(
        "127.0.0.1",
        Some(peer.port),
        &auth,
        Some("fixture-password-not-real"),
        None
    )
    .await
    .is_err());
    assert!(
        !peer.login_seen().await,
        "default PKI must reject the untrusted peer before login"
    );
    let mut peer = SqlPeer::start().await;
    assert_ne!(accepted.sha256, fingerprint(&peer.der));
    assert!(crate::sql::probe::connect(
        "127.0.0.1",
        Some(peer.port),
        &auth,
        Some("fixture-password-not-real"),
        Some(&accepted)
    )
    .await
    .is_err());
    assert!(
        !peer.login_seen().await,
        "a changed certificate must not receive credentials"
    );
}

#[test]
fn trusting_requires_a_complete_explicit_fingerprint() {
    for sha256 in ["", "abc", "not-a-fingerprint"] {
        assert!(validate(Some(&SqlCertificateTrust {
            sha256: sha256.into()
        }))
        .is_err());
    }
    assert!(validate(None).is_ok());
    assert!(validate(Some(&SqlCertificateTrust {
        sha256: "ab".repeat(32)
    }))
    .is_ok());
}
