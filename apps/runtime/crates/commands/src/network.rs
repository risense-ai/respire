//! Socket waits belong to asynchronous transport tasks, never command workers.
use std::future::Future;
use std::io;
use std::pin::Pin;
use std::sync::OnceLock;
use std::task::{Context, Poll};
use std::time::Duration;

pub(crate) const IO_WAIT: Duration = Duration::from_secs(10);

pub(crate) struct Listener(pub tokio::net::TcpListener);
pub(crate) struct Socket {
    stream: tokio::net::TcpStream,
    write_deadline: Option<Pin<Box<tokio::time::Sleep>>>,
}
#[derive(Clone, Copy)]
pub(crate) struct Peer(pub std::net::SocketAddr);

impl axum::extract::connect_info::Connected<axum::serve::IncomingStream<'_, Listener>> for Peer {
    fn connect_info(stream: axum::serve::IncomingStream<'_, Listener>) -> Self {
        Self(*stream.remote_addr())
    }
}

#[derive(Clone, Copy)]
pub(crate) struct LocalAddr(pub std::net::SocketAddr);

#[derive(Clone, Copy)]
pub(crate) struct ConnectionPeer {
    pub(crate) remote: std::net::SocketAddr,
    pub(crate) local: Option<std::net::SocketAddr>,
}

impl axum::extract::connect_info::Connected<axum::serve::IncomingStream<'_, Listener>>
    for ConnectionPeer
{
    fn connect_info(stream: axum::serve::IncomingStream<'_, Listener>) -> Self {
        Self {
            remote: *stream.remote_addr(),
            local: stream.io().local_addr().ok(),
        }
    }
}

impl axum::serve::Listener for Listener {
    type Io = Socket;
    type Addr = std::net::SocketAddr;
    async fn accept(&mut self) -> (Socket, Self::Addr) {
        loop {
            match self.0.accept().await {
                Ok((stream, peer)) => {
                    return (
                        Socket {
                            stream,
                            write_deadline: None,
                        },
                        peer,
                    )
                }
                Err(error) => {
                    eprintln!("runtime HTTP accept failed: {error}");
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
            }
        }
    }
    fn local_addr(&self) -> io::Result<Self::Addr> {
        self.0.local_addr()
    }
}

impl tokio::io::AsyncRead for Socket {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buffer: &mut tokio::io::ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_read(cx, buffer)
    }
}

impl Socket {
    pub(crate) fn local_addr(&self) -> io::Result<std::net::SocketAddr> {
        self.stream.local_addr()
    }

    fn stalled(&mut self, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let deadline = self
            .write_deadline
            .get_or_insert_with(|| Box::pin(tokio::time::sleep(IO_WAIT)));
        if deadline.as_mut().poll(cx).is_ready() {
            Poll::Ready(Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "runtime response write stalled",
            )))
        } else {
            Poll::Pending
        }
    }
}

impl tokio::io::AsyncWrite for Socket {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<io::Result<usize>> {
        match Pin::new(&mut self.stream).poll_write(cx, bytes) {
            Poll::Ready(result) => {
                self.write_deadline = None;
                Poll::Ready(result)
            }
            Poll::Pending => self.stalled(cx).map_ok(|_| 0),
        }
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match Pin::new(&mut self.stream).poll_flush(cx) {
            Poll::Ready(result) => {
                self.write_deadline = None;
                Poll::Ready(result)
            }
            Poll::Pending => self.stalled(cx),
        }
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }
}

pub(crate) fn runtime() -> anyhow::Result<&'static tokio::runtime::Runtime> {
    static NETWORK: OnceLock<Result<tokio::runtime::Runtime, String>> = OnceLock::new();
    NETWORK
        .get_or_init(|| {
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .thread_name("runtime-network")
                // Blocking admission can enter the same command/parser frames
                // as resident read workers. Keep their established stack size;
                // a small Tokio default aborts the process on real diagnostics.
                .thread_stack_size(16 * 1024 * 1024)
                .enable_all()
                .build()
                .map_err(|error| error.to_string())
        })
        .as_ref()
        .map_err(|error| anyhow::anyhow!("network runtime: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{extract::ConnectInfo, routing::get, Router};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[test]
    fn connection_peer_on_loopback_listener() -> anyhow::Result<()> {
        runtime()?.block_on(assert_connection_peer("127.0.0.1:0"))
    }

    #[test]
    fn connection_peer_on_wildcard_listener() -> anyhow::Result<()> {
        runtime()?.block_on(assert_connection_peer("0.0.0.0:0"))
    }

    async fn assert_connection_peer(bind: &str) -> anyhow::Result<()> {
        let listener = tokio::net::TcpListener::bind(bind).await?;
        let port = listener.local_addr()?.port();
        let app = Router::new().route(
            "/",
            get(
                |ConnectInfo(peer): ConnectInfo<ConnectionPeer>| async move {
                    format!("{} {:?}", peer.remote, peer.local)
                },
            ),
        );
        let server = tokio::spawn(async move {
            axum::serve(
                Listener(listener),
                app.into_make_service_with_connect_info::<ConnectionPeer>(),
            )
            .await
        });

        let result = tokio::time::timeout(IO_WAIT, async {
            let mut client = tokio::net::TcpStream::connect(("127.0.0.1", port)).await?;
            let expected = format!("{} Some({})", client.local_addr()?, client.peer_addr()?);
            client
                .write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
                .await?;
            let mut response = String::new();
            client.read_to_string(&mut response).await?;
            assert_eq!(
                response.split_once("\r\n\r\n").map(|(_, body)| body),
                Some(expected.as_str())
            );
            Ok(())
        })
        .await;
        server.abort();
        result?
    }
}
