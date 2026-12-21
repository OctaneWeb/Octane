use std::future::{poll_fn, Future};
use std::io;
use std::mem::MaybeUninit;
use std::pin::{pin, Pin};
use std::task::Poll;
use std::time::Duration;
use tokio::io::{AsyncRead, ReadBuf};
use tokio::time::{sleep_until, Instant, Sleep};

// Bytes read at once while waiting for a request or its body
pub(crate) const READ_SIZE: usize = 8192;

/// Append one read's worth of bytes from `reader` to `data`, returning how
/// many arrived, 0 at the end of the stream.
///
/// The read buffer only lives on the stack while the read is polled, so a
/// connection waiting here for its next request doesn't hold 8 KiB of it.
pub(crate) async fn read_some<R: AsyncRead + Unpin>(
    reader: &mut R,
    data: &mut Vec<u8>,
) -> io::Result<usize> {
    poll_fn(|cx| {
        let mut storage = [MaybeUninit::<u8>::uninit(); READ_SIZE];
        let mut buf = ReadBuf::uninit(&mut storage);
        match Pin::new(&mut *reader).poll_read(cx, &mut buf) {
            Poll::Ready(Ok(())) => {
                data.extend_from_slice(buf.filled());
                Poll::Ready(Ok(buf.filled().len()))
            }
            Poll::Ready(Err(error)) => Poll::Ready(Err(error)),
            Poll::Pending => Poll::Pending,
        }
    })
    .await
}

/// Run `future` for at most `limit`, `None` if it ran out of time. Without a
/// limit it runs to completion.
#[cfg(any(feature = "rustls", feature = "openSSL", test))]
pub(crate) async fn within<F: Future>(limit: Option<Duration>, future: F) -> Option<F::Output> {
    match limit {
        Some(limit) => tokio::time::timeout(limit, future).await.ok(),
        None => Some(future.await),
    }
}

/// [`within`] for a connection's successive waits, reusing one timer.
///
/// A new timeout clones the runtime's handle, a reference count every worker
/// thread shares, and registers a timer of its own, so a connection keeps
/// one timer for all its waits. It isn't moved for every wait either: that
/// reads the clock, a cost every request would pay. A wait that starts while
/// the timer is set for an earlier one keeps it, and when it goes off gets a
/// full limit from then instead of ending. So a wait ends between one and
/// two limits after it started, and the clock is read about once a limit
/// while the connection is busy.
pub(crate) struct Deadline {
    /// How long each wait may take, `None` for no limit
    pub(crate) limit: Option<Duration>,
    sleep: Option<Pin<Box<Sleep>>>,
    // the limit the timer was set for, `None` before it was
    armed: Option<Duration>,
    // whether a wait started after the timer was set, which gets more time
    // when it goes off
    renewed: bool,
}

impl Deadline {
    pub(crate) fn new(limit: Option<Duration>) -> Self {
        Self {
            limit,
            sleep: None,
            armed: None,
            renewed: false,
        }
    }

    /// Run `future` for at least `limit`, and less than twice that, `None`
    /// if it ran out of time
    pub(crate) async fn run<F: Future>(&mut self, future: F) -> Option<F::Output> {
        let limit = match self.limit {
            Some(limit) => limit,
            None => return Some(future.await),
        };
        let sleep = match &mut self.sleep {
            // set for an earlier wait with the same limit, which this one
            // started after
            Some(sleep) if self.armed == Some(limit) => {
                self.renewed = true;
                sleep
            }
            sleep => {
                let deadline = Instant::now() + limit;
                self.armed = Some(limit);
                self.renewed = false;
                match sleep {
                    Some(sleep) => {
                        sleep.as_mut().reset(deadline);
                        sleep
                    }
                    None => sleep.insert(Box::pin(sleep_until(deadline))),
                }
            }
        };
        let renewed = &mut self.renewed;
        let mut future = pin!(future);
        poll_fn(|cx| {
            if let Poll::Ready(output) = future.as_mut().poll(cx) {
                return Poll::Ready(Some(output));
            }
            while sleep.as_mut().poll(cx).is_ready() {
                if !std::mem::take(renewed) {
                    return Poll::Ready(None);
                }
                // the timer was for a wait before this one, which gets a
                // whole limit from now
                sleep.as_mut().reset(Instant::now() + limit);
            }
            Poll::Pending
        })
        .await
    }
}
