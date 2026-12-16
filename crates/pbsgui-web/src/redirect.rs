//! Plain HTTP on a TLS-enabled socket can only redirect, never reach the app.
use std::{convert::Infallible, future::Future, io, pin::Pin, time::Duration};

use axum::http::{header, uri::Authority, Request, Response, StatusCode};
use axum_server::accept::Accept;
use http_body_util::Full;
use hyper::{body::Bytes, service::service_fn};
use hyper_util::rt::TokioIo;
use tokio::net::TcpStream;

#[derive(Clone)]
pub(crate) struct RedirectAcceptor<A> {
    tls: A,
    origin: Option<String>,
}
impl<A> RedirectAcceptor<A> {
    pub fn new(tls: A, origin: Option<String>) -> Self {
        Self { tls, origin }
    }
}
impl<A, S> Accept<TcpStream, S> for RedirectAcceptor<A>
where
    A: Accept<TcpStream, S> + Clone + Send + 'static,
    A::Future: Send,
    S: Send + 'static,
{
    type Stream = A::Stream;
    type Service = A::Service;
    type Future = Pin<Box<dyn Future<Output = io::Result<(Self::Stream, Self::Service)>> + Send>>;

    fn accept(&self, stream: TcpStream, service: S) -> Self::Future {
        let tls = self.tls.clone();
        let origin = self.origin.clone();
        Box::pin(async move {
            let mut first = [0; 1];
            let count = tokio::time::timeout(Duration::from_secs(5), stream.peek(&mut first))
                .await
                .map_err(|_| {
                    io::Error::new(io::ErrorKind::TimedOut, "HTTP/TLS detection timed out")
                })??;
            if count == 0 {
                return Err(io::Error::from(io::ErrorKind::UnexpectedEof));
            }
            if first[0] == 0x16 {
                return tls.accept(stream, service).await;
            }
            // Use Hyper's HTTP parser with bounded headers/time. No request body
            // is read, no app handler is invoked and no session cookie is issued.
            let redirect = service_fn(move |request: Request<hyper::body::Incoming>| {
                let response = response(&request, origin.as_deref());
                async move { Ok::<_, Infallible>(response) }
            });
            let _ = tokio::time::timeout(
                Duration::from_secs(5),
                hyper::server::conn::http1::Builder::new()
                    .max_buf_size(8192)
                    .max_headers(32)
                    .keep_alive(false)
                    .serve_connection(TokioIo::new(stream), redirect),
            )
            .await;
            Err(io::Error::new(
                io::ErrorKind::ConnectionAborted,
                "HTTP redirect completed",
            ))
        })
    }
}

fn response<B>(request: &Request<B>, origin: Option<&str>) -> Response<Full<Bytes>> {
    let destination = origin.map(str::to_owned).or_else(|| {
        let values = request.headers().get_all(header::HOST);
        if values.iter().count() != 1 {
            return None;
        }
        let raw = values.iter().next()?.to_str().ok()?;
        if raw.contains(['@', '\\', '/', '#', '?']) || raw.chars().any(char::is_whitespace) {
            return None;
        }
        let host: Authority = raw.parse().ok()?;
        if host.host().is_empty()
            || host.host() == "*"
            || (host.port().is_some() && host.port_u16().is_none())
        {
            return None;
        }
        url::Url::parse(&format!("https://{raw}")).ok()?;
        Some(format!("https://{host}"))
    });
    let mut reply = Response::builder()
        .header(header::CACHE_CONTROL, "no-store")
        .header(header::CONNECTION, "close");
    if let Some(origin) = destination {
        let path = request
            .uri()
            .path_and_query()
            .map(|p| p.as_str())
            .unwrap_or("/");
        reply = reply
            .status(StatusCode::TEMPORARY_REDIRECT)
            .header(header::LOCATION, format!("{origin}{path}"));
    } else {
        reply = reply.status(StatusCode::BAD_REQUEST);
    }
    reply
        .body(Full::new(Bytes::new()))
        .expect("validated redirect headers")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn redirect_preserves_host_port_path_and_query_without_forwarded_header_trust() {
        for host in ["db01:8079", "[::1]:8585", "backup.example"] {
            let request = Request::builder()
                .uri("/settings?tab=tls")
                .header(header::HOST, host)
                .header("x-forwarded-host", "attacker.example")
                .body(())
                .unwrap();
            let reply = response(&request, None);
            assert_eq!(reply.status(), StatusCode::TEMPORARY_REDIRECT);
            assert_eq!(
                reply.headers()[header::LOCATION],
                format!("https://{host}/settings?tab=tls")
            );
            assert!(!reply.headers().contains_key(header::SET_COOKIE));
        }
    }
    #[test]
    fn restricted_origin_is_canonical_and_untrusted_host_values_fail_closed() {
        let request = Request::builder()
            .uri("/api/session")
            .header(header::HOST, "wrong.example")
            .body(())
            .unwrap();
        assert_eq!(
            response(&request, Some("https://approved.example:8079")).headers()[header::LOCATION],
            "https://approved.example:8079/api/session"
        );
        for host in [
            "user@bad.example",
            "bad.example/path",
            "bad.example\\path",
            "*",
            "bad.example:99999",
        ] {
            let request = Request::builder()
                .uri("/")
                .header(header::HOST, host)
                .body(())
                .unwrap();
            assert_eq!(
                response(&request, None).status(),
                StatusCode::BAD_REQUEST,
                "{host}"
            );
        }
        assert_eq!(
            response(&Request::new(()), None).status(),
            StatusCode::BAD_REQUEST
        );
    }
}
