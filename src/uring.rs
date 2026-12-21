//! Connections read and written through io_uring with tokio's `NetRing`,
//! rather than through epoll. On Linux, with the `io-uring` feature and
//! `--cfg tokio_unstable`.
//!
//! Each read and each write of a connection is one operation submitted to
//! the io_uring instance of the runtime, which the stream keeps until it
//! completes. A receive doesn't take a buffer of its connection: once data
//! arrives, the kernel picks one from a pool the server's connections share,
//! and the stream copies the bytes out and gives it back right away. So a
//! connection waiting for its next request holds no buffer, as with epoll
//! (see `read_some`).

use crate::connection::WRITE_BUFFER;
use crate::util::READ_SIZE;
use std::future::Future;
use std::io::{self, IoSlice};
use std::mem;
use std::net::{Shutdown, TcpStream as StdTcpStream};
use std::pin::Pin;
use std::sync::Arc;
use std::task::{ready, Context, Poll};
use tokio::io::uring::{BufPool, NetBuf, NetRing, NetSubmit};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;

/// The most buffers in the pool that receives share. A buffer is only out of
/// the pool from when data arrives until its connection copies the bytes out,
/// so a few cover many connections, and a receive that finds none left reads
/// into a buffer of its own.
const MAX_POOLED: usize = 256;

/// The completion of one `NetRing` operation
type Completion = (io::Result<usize>, Option<NetBuf>);

/// Turns the connections the server accepts into [`Socket`]s, served through
/// io_uring when the runtime can do it.
#[derive(Clone)]
pub(crate) struct Sockets {
    /// The buffers receives take, `None` when connections go through epoll
    pool: Option<Arc<BufPool>>,
}

impl Sockets {
    /// For a server with at most `max_connections` connections open at once.
    ///
    /// Connections go through epoll when the current runtime has no io_uring:
    /// it was built without `enable_all` or `enable_io_uring`, or the kernel
    /// has none, refuses it, or is older than 5.19, which added the buffer
    /// rings the pool is made of.
    pub(crate) fn new(max_connections: usize) -> Sockets {
        let count = max_connections.clamp(1, MAX_POOLED).next_power_of_two();
        let pool = BufPool::new(count as u16, READ_SIZE).ok();
        Sockets {
            pool: pool.map(Arc::new),
        }
    }

    /// Serve `stream` through io_uring if it can be, otherwise through epoll
    pub(crate) fn socket(&self, stream: TcpStream) -> io::Result<Socket> {
        Ok(match &self.pool {
            // taken out of epoll, which would otherwise be woken up by it too
            Some(pool) => Socket::Ring(RingStream::new(stream.into_std()?, Arc::clone(pool))),
            None => Socket::Epoll(stream),
        })
    }
}

/// An accepted connection
pub(crate) enum Socket {
    Epoll(TcpStream),
    Ring(RingStream),
}

impl AsyncRead for Socket {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Socket::Epoll(stream) => Pin::new(stream).poll_read(cx, buf),
            Socket::Ring(stream) => Pin::new(stream).poll_read(cx, buf),
        }
    }
}

impl AsyncWrite for Socket {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        data: &[u8],
    ) -> Poll<io::Result<usize>> {
        match self.get_mut() {
            Socket::Epoll(stream) => Pin::new(stream).poll_write(cx, data),
            Socket::Ring(stream) => Pin::new(stream).poll_write(cx, data),
        }
    }

    fn poll_write_vectored(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        data: &[IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        match self.get_mut() {
            Socket::Epoll(stream) => Pin::new(stream).poll_write_vectored(cx, data),
            Socket::Ring(stream) => Pin::new(stream).poll_write_vectored(cx, data),
        }
    }

    fn is_write_vectored(&self) -> bool {
        match self {
            Socket::Epoll(stream) => stream.is_write_vectored(),
            Socket::Ring(stream) => stream.is_write_vectored(),
        }
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Socket::Epoll(stream) => Pin::new(stream).poll_flush(cx),
            Socket::Ring(stream) => Pin::new(stream).poll_flush(cx),
        }
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Socket::Epoll(stream) => Pin::new(stream).poll_shutdown(cx),
            Socket::Ring(stream) => Pin::new(stream).poll_shutdown(cx),
        }
    }
}

/// A TCP connection read and written through io_uring.
///
/// It behaves as a `TcpStream` does: a read returns the bytes that arrived,
/// and a write returns once its bytes are in the socket, so a flush has
/// nothing to do. TLS libraries rely on that, OpenSSL takes a flush that
/// isn't done for an error.
///
/// A read or a write that isn't done when it's polled stays in flight in the
/// stream, and polling again, from the same future or another one, picks up
/// where it was. Bytes that arrive for a read given up on, say for a timeout,
/// go to the next read. A write in flight has handed its bytes to the kernel
/// already, so the next write must be the same one again, as when a write is
/// retried: it returns how many of them were sent. Dropping the stream
/// cancels what's in flight, and the kernel keeps the socket open until
/// that's done.
pub(crate) struct RingStream {
    socket: Arc<StdTcpStream>,
    pool: Arc<BufPool>,
    /// The receive in flight, and whether the kernel picks its buffer from
    /// the pool
    recv: Option<(NetSubmit, bool)>,
    /// Bytes received that the read that got them had no room for,
    /// `unread[taken..]` haven't been read yet
    unread: Vec<u8>,
    taken: usize,
    /// The send in flight. Writes copy their bytes into `out`, which the
    /// send takes and gives back.
    send: Option<NetSubmit>,
    out: Vec<u8>,
}

impl RingStream {
    fn new(socket: StdTcpStream, pool: Arc<BufPool>) -> Self {
        RingStream {
            socket: Arc::new(socket),
            pool,
            recv: None,
            unread: Vec::new(),
            taken: 0,
            send: None,
            out: Vec::new(),
        }
    }
}

/// The completion of the one operation a `NetRing` was submitted with
fn only(done: Vec<Completion>) -> Completion {
    done.into_iter()
        .next()
        .expect("a submission completes once per operation")
}

impl AsyncRead for RingStream {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        loop {
            if this.taken < this.unread.len() {
                let n = buf.remaining().min(this.unread.len() - this.taken);
                buf.put_slice(&this.unread[this.taken..this.taken + n]);
                this.taken += n;
                if this.taken == this.unread.len() {
                    // the next receive takes a buffer of the pool, so a
                    // connection waiting for more keeps none
                    this.unread = Vec::new();
                    this.taken = 0;
                }
                return Poll::Ready(Ok(()));
            }
            if buf.remaining() == 0 {
                return Poll::Ready(Ok(()));
            }
            let (socket, pool) = (&this.socket, &this.pool);
            let (recv, pooled) = this.recv.get_or_insert_with(|| {
                let recv = NetRing::new().recv_pooled(socket.clone(), pool).submit();
                (recv, true)
            });
            let pooled = *pooled;
            let done = ready!(Pin::new(recv).poll(cx));
            this.recv = None;
            match only(done) {
                (Ok(_), Some(NetBuf::Pooled(bytes))) => {
                    // the buffer goes back to the pool when this returns, what
                    // doesn't fit in `buf` is kept for the next read
                    let n = buf.remaining().min(bytes.len());
                    buf.put_slice(&bytes[..n]);
                    this.unread.extend_from_slice(&bytes[n..]);
                    return Poll::Ready(Ok(()));
                }
                // read out at the top of the loop, empty at the end of the
                // stream
                (Ok(_), Some(NetBuf::Vec(bytes))) if !bytes.is_empty() => this.unread = bytes,
                // the end of the stream
                (Ok(_), _) => return Poll::Ready(Ok(())),
                (Err(error), _) if pooled && error.raw_os_error() == Some(libc::ENOBUFS) => {
                    // Every buffer of the pool is out. The bytes are still in
                    // the socket, for a receive with a buffer of its own.
                    let own = Vec::with_capacity(READ_SIZE);
                    let recv = NetRing::new().recv(this.socket.clone(), own).submit();
                    this.recv = Some((recv, false));
                }
                (Err(error), _) => return Poll::Ready(Err(error)),
            }
        }
    }
}

impl AsyncWrite for RingStream {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        data: &[u8],
    ) -> Poll<io::Result<usize>> {
        self.poll_write_vectored(cx, &[IoSlice::new(data)])
    }

    /// Sends a copy of the start of `data`, at most [`WRITE_BUFFER`] bytes, as
    /// the kernel needs a buffer it owns, and returns how many bytes were sent
    /// once they're in the socket. A send to a stream socket sends them all,
    /// unless it fails partway.
    fn poll_write_vectored(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        data: &[IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        let this = self.get_mut();
        let send = match &mut this.send {
            // a retry of the write that started it
            Some(send) => send,
            None => {
                let mut out = mem::take(&mut this.out);
                for slice in data {
                    let n = slice.len().min(WRITE_BUFFER - out.len());
                    out.extend_from_slice(&slice[..n]);
                    if n < slice.len() {
                        break;
                    }
                }
                if out.is_empty() {
                    this.out = out;
                    return Poll::Ready(Ok(0));
                }
                let send = NetRing::new().send(this.socket.clone(), out).submit();
                this.send.insert(send)
            }
        };
        let done = ready!(Pin::new(send).poll(cx));
        this.send = None;
        let (result, out) = only(done);
        if let Some(NetBuf::Vec(mut out)) = out {
            out.clear();
            this.out = out;
        }
        Poll::Ready(result)
    }

    fn is_write_vectored(&self) -> bool {
        true
    }

    /// Bytes are in the socket once their write returns
    fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(self.socket.shutdown(Shutdown::Write))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;
    use tokio::time::{sleep, timeout};

    /// A connection's two ends: the server's, accepted through `sockets`, and
    /// the client's
    async fn pair(sockets: &Sockets) -> (Socket, TcpStream) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let client = TcpStream::connect(listener.local_addr().unwrap())
            .await
            .unwrap();
        let (server, _) = listener.accept().await.unwrap();
        (sockets.socket(server).unwrap(), client)
    }

    /// The server's end through io_uring, or `None` where the kernel can't
    /// serve connections that way
    async fn ring_pair(max_connections: usize) -> Option<(RingStream, TcpStream)> {
        match pair(&Sockets::new(max_connections)).await {
            (Socket::Ring(server), client) => Some((server, client)),
            (Socket::Epoll(_), _) => {
                eprintln!("io_uring isn't available here, skipped");
                None
            }
        }
    }

    #[test]
    fn sockets_can_move_between_threads() {
        fn send_sync<T: Send + Sync>() {}
        send_sync::<Socket>();
        send_sync::<Sockets>();
    }

    #[tokio::test]
    async fn reads_and_writes_go_through_the_ring() {
        let (mut server, mut client) = match ring_pair(16).await {
            Some(pair) => pair,
            None => return,
        };
        client.write_all(b"ping").await.unwrap();
        let mut buf = [0; 4];
        server.read_exact(&mut buf).await.unwrap();
        assert_eq!(&buf, b"ping");
        server.write_all(b"pong").await.unwrap();
        server.flush().await.unwrap();
        client.read_exact(&mut buf).await.unwrap();
        assert_eq!(&buf, b"pong");
    }

    #[tokio::test]
    async fn a_short_read_keeps_the_rest_for_the_next() {
        let (mut server, mut client) = match ring_pair(16).await {
            Some(pair) => pair,
            None => return,
        };
        let sent: Vec<u8> = (0..100).collect();
        client.write_all(&sent).await.unwrap();
        client.shutdown().await.unwrap();
        let mut start = [0; 10];
        server.read_exact(&mut start).await.unwrap();
        assert_eq!(start[..], sent[..10]);
        let mut rest = Vec::new();
        server.read_to_end(&mut rest).await.unwrap();
        assert_eq!(rest[..], sent[10..]);
        // read out, so nothing is held while waiting
        assert_eq!(server.unread.capacity(), 0);
    }

    #[tokio::test]
    async fn a_read_given_up_on_loses_nothing() {
        let (mut server, mut client) = match ring_pair(16).await {
            Some(pair) => pair,
            None => return,
        };
        let mut buf = [0; 4];
        let waited = timeout(Duration::from_millis(50), server.read(&mut buf)).await;
        assert!(waited.is_err());
        // arrives for the receive still in flight
        client.write_all(b"late").await.unwrap();
        server.read_exact(&mut buf).await.unwrap();
        assert_eq!(&buf, b"late");
    }

    #[tokio::test]
    async fn reads_go_on_when_the_pool_runs_out() {
        // one buffer, which `held` takes
        let sockets = Sockets::new(1);
        let (held, mut held_client) = match pair(&sockets).await {
            (Socket::Ring(held), client) => (held, client),
            (Socket::Epoll(_), _) => return eprintln!("io_uring isn't available here, skipped"),
        };
        held_client.write_all(b"x").await.unwrap();
        let pool = sockets.pool.as_ref().unwrap();
        let done = NetRing::new()
            .recv_pooled(held.socket.clone(), pool)
            .submit()
            .await;
        let buffer = match only(done) {
            (Ok(1), Some(NetBuf::Pooled(buffer))) => buffer,
            other => panic!("didn't take the pool's buffer: {:?}", other),
        };

        let (mut server, mut client) = match pair(&sockets).await {
            (Socket::Ring(server), client) => (server, client),
            (Socket::Epoll(_), _) => unreachable!(),
        };
        client.write_all(b"data").await.unwrap();
        let mut buf = [0; 4];
        server.read_exact(&mut buf).await.unwrap();
        assert_eq!(&buf, b"data");
        drop(buffer);
    }

    #[tokio::test]
    async fn large_writes_arrive_whole_and_in_order() {
        let (mut server, mut client) = match ring_pair(16).await {
            Some(pair) => pair,
            None => return,
        };
        let sent: Vec<u8> = (0..(1 << 20)).map(|i| (i % 251) as u8).collect();
        let reader = tokio::spawn(async move {
            let mut received = Vec::new();
            client.read_to_end(&mut received).await.unwrap();
            received
        });
        server.write_all(&sent).await.unwrap();
        server.shutdown().await.unwrap();
        assert!(reader.await.unwrap() == sent);
        // a write takes at most this many bytes, which bounds the copy kept
        assert!(server.out.capacity() <= WRITE_BUFFER);
    }

    #[tokio::test]
    async fn vectored_writes_go_out_in_one_send() {
        let (mut server, mut client) = match ring_pair(16).await {
            Some(pair) => pair,
            None => return,
        };
        let parts = [
            IoSlice::new(b"one "),
            IoSlice::new(b"two "),
            IoSlice::new(b"three"),
        ];
        let n = server.write_vectored(&parts).await.unwrap();
        assert_eq!(n, 13);
        server.flush().await.unwrap();
        let mut buf = [0; 13];
        client.read_exact(&mut buf).await.unwrap();
        assert_eq!(&buf, b"one two three");
    }

    #[tokio::test]
    async fn a_write_left_in_flight_is_finished_by_its_retry() {
        let (mut server, mut client) = match ring_pair(16).await {
            Some(pair) => pair,
            None => return,
        };
        let chunk = vec![7; WRITE_BUFFER];
        let mut written = 0;
        // the client doesn't read until a write waits for room in the socket
        loop {
            match timeout(Duration::from_millis(50), server.write(&chunk)).await {
                Ok(wrote) => written += wrote.unwrap(),
                Err(_) => break,
            }
            assert!(written < 1 << 30, "the socket never filled up");
        }
        let reader = tokio::spawn(async move {
            let mut received = Vec::new();
            client.read_to_end(&mut received).await.unwrap();
            received.len()
        });
        // finishes the send in flight rather than send the chunk twice
        written += server.write(&chunk).await.unwrap();
        server.shutdown().await.unwrap();
        assert_eq!(reader.await.unwrap(), written);
    }

    #[tokio::test]
    async fn writing_to_a_closed_connection_fails() {
        let (mut server, client) = match ring_pair(16).await {
            Some(pair) => pair,
            None => return,
        };
        drop(client);
        // the first sends can still land in the socket buffer, until the
        // client's reset arrives
        for _ in 0..100 {
            if server.write_all(b"anyone?").await.is_err() {
                return;
            }
            sleep(Duration::from_millis(10)).await;
        }
        panic!("writing to a closed connection kept succeeding");
    }
}
