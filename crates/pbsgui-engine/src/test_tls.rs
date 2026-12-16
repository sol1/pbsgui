//! Loopback-only TLS fixtures. No SQL/PBS installation or credential store is used.
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_rustls::{rustls, TlsAcceptor};

pub fn identity() -> (Arc<rustls::ServerConfig>, Vec<u8>) {
    let key = rcgen::KeyPair::generate().unwrap();
    let mut parameters =
        rcgen::CertificateParams::new(vec!["different-host.invalid".into()]).unwrap();
    parameters.not_before = rcgen::date_time_ymd(2019, 1, 1);
    parameters.not_after = rcgen::date_time_ymd(2020, 1, 1);
    let certificate = parameters.self_signed(&key).unwrap();
    let der = certificate.der().to_vec();
    let config = rustls::ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_protocol_versions(&[&rustls::version::TLS12])
    .unwrap()
    .with_no_client_auth()
    .with_single_cert(
        vec![certificate.der().clone()],
        rustls::pki_types::PrivateKeyDer::Pkcs8(key.serialize_der().into()),
    )
    .unwrap();
    (Arc::new(config), der)
}

pub struct Pbs {
    pub address: std::net::SocketAddr,
    pub der: Vec<u8>,
    pub requests: Arc<Mutex<Vec<String>>>,
    task: tokio::task::JoinHandle<()>,
}
impl Drop for Pbs {
    fn drop(&mut self) {
        self.task.abort();
    }
}
impl Pbs {
    pub async fn start(
        response: impl Fn(&str) -> (u16, serde_json::Value) + Send + Sync + 'static,
    ) -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let (config, der) = identity();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let observed = requests.clone();
        let response = Arc::new(response);
        let task = tokio::spawn(async move {
            while let Ok((tcp, _)) = listener.accept().await {
                let acceptor = TlsAcceptor::from(config.clone());
                let observed = observed.clone();
                let response = response.clone();
                tokio::spawn(async move {
                    let _=tokio::time::timeout(std::time::Duration::from_secs(3),async {
                        let Ok(mut tls)=acceptor.accept(tcp).await else {return;};
                        let mut bytes=Vec::new(); let mut byte=[0;1];
                        while bytes.len()<16384 && !bytes.ends_with(b"\r\n\r\n") {
                            match tls.read(&mut byte).await {Ok(1)=>bytes.push(byte[0]),_=>return}
                        }
                        let request=String::from_utf8(bytes).unwrap();
                        observed.lock().unwrap().push(request.clone());
                        let (status,value)=response(&request);
                        let body=serde_json::to_vec(&value).unwrap();
                        let header=format!("HTTP/1.1 {status} Fixture\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",body.len());
                        if tls.write_all(header.as_bytes()).await.is_ok() {let _=tls.write_all(&body).await;let _=tls.shutdown().await;}
                    }).await;
                });
            }
        });
        Self {
            address,
            der,
            requests,
            task,
        }
    }
    pub fn fingerprint(&self) -> String {
        crate::sql::certificate::fingerprint(&self.der)
    }
}
