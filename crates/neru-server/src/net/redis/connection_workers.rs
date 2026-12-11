use std::{env, future::poll_fn, io, net::SocketAddr, num::NonZeroUsize, thread};
use tokio::net::{TcpListener, TcpStream};
use tokio::runtime::{Builder, Handle};
use tokio_util::sync::CancellationToken;

/// Each worker polls its own sockets and runs their connection tasks on the same thread.
pub(super) struct ConnectionWorkers {
    workers: Vec<(Handle, thread::JoinHandle<()>)>,
    stop: CancellationToken,
    next: usize,
}

impl ConnectionWorkers {
    pub(super) fn start() -> io::Result<Self> {
        let count = match env::var("TOKIO_WORKER_THREADS") {
            Ok(value) => value.parse::<NonZeroUsize>().map_err(|error| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("invalid TOKIO_WORKER_THREADS: {error}"),
                )
            })?,
            Err(env::VarError::NotPresent) => {
                thread::available_parallelism().unwrap_or(NonZeroUsize::MIN)
            }
            Err(error) => return Err(io::Error::new(io::ErrorKind::InvalidInput, error)),
        };
        let mut pool = Self {
            workers: Vec::new(),
            stop: CancellationToken::new(),
            next: 0,
        };
        for index in 0..count.get() {
            let runtime = Builder::new_current_thread().enable_all().build()?;
            let handle = runtime.handle().clone();
            let stop = pool.stop.clone();
            let thread = thread::Builder::new()
                .name(format!("neru-io-{index}"))
                .spawn(move || runtime.block_on(stop.cancelled()))?;
            pool.workers.push((handle, thread));
        }
        Ok(pool)
    }

    /// Accept on the listener's readiness notification, registering the new
    /// socket with its worker on the first poll that succeeds.
    pub(super) async fn accept(
        &mut self,
        listener: &TcpListener,
    ) -> io::Result<(TcpStream, SocketAddr, &Handle)> {
        let index = self.next;
        let worker = &self.workers[index].0;
        let (socket, peer) = poll_fn(|cx| {
            // Tokio registers an accepted stream with the current reactor.
            // The guard stays within one poll and never crosses an await.
            let _entered = worker.enter();
            listener.poll_accept(cx)
        })
        .await?;
        self.next = (index + 1) % self.workers.len();
        Ok((socket, peer, worker))
    }
}

impl Drop for ConnectionWorkers {
    fn drop(&mut self) {
        self.stop.cancel();
        for (_, thread) in self.workers.drain(..) {
            let _ = thread.join();
        }
    }
}
