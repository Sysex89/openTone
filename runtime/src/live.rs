//! The live link: a running game's engine reporting what it plays to an editor on the same
//! machine, read-only. The game turns it on ([`crate::AudioEngineHandle::enable_live_link`]);
//! the handle sends a [`LiveSnapshot`] as a line of JSON several times a second to every
//! client connected to `127.0.0.1` on its port. A thread writes to the clients, so a slow or
//! gone client never holds up the game: a snapshot it is not ready for is skipped (only the
//! newest matters), and closing the link cuts off a write under way.

use std::io::{self, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

pub use opentone_format::live::LiveSnapshot;

/// How often a snapshot goes out, at most.
const INTERVAL: Duration = Duration::from_millis(50);

/// The link's end in the handle.
pub(crate) struct LiveLink {
    /// To the writer, which holds at most one line waiting.
    lines: Option<mpsc::SyncSender<String>>,
    pub(crate) port: u16,
    last: Option<Instant>,
    shutdown: Arc<AtomicBool>,
    clients: Arc<Mutex<Vec<TcpStream>>>,
    accept_thread: Option<JoinHandle<()>>,
    write_thread: Option<JoinHandle<()>>,
}

impl LiveLink {
    /// Listen on `127.0.0.1:port` (0: a free port).
    pub(crate) fn start(port: u16) -> io::Result<Self> {
        let listener = TcpListener::bind(("127.0.0.1", port))?;
        let port = listener.local_addr()?.port();
        let clients: Arc<Mutex<Vec<TcpStream>>> = Arc::default();
        let shutdown = Arc::new(AtomicBool::new(false));
        // The writer first: should the accept thread then fail to start, the writer ends as
        // its channel closes, and the listener (in the closure not run) closes with it.
        let (lines, receive) = mpsc::sync_channel::<String>(1);
        let writing = clients.clone();
        let write_stop = shutdown.clone();
        let write_thread = std::thread::Builder::new()
            .name("live link write".into())
            .spawn(move || {
                for line in receive {
                    if write_stop.load(Ordering::Acquire) {
                        break;
                    }
                    write_to_clients(&writing, line.as_bytes());
                }
            })?;
        let accepting = clients.clone();
        let accept_stop = shutdown.clone();
        let accept_thread = std::thread::Builder::new()
            .name("live link accept".into())
            .spawn(move || {
                for stream in listener.incoming().flatten() {
                    if accept_stop.load(Ordering::Acquire) {
                        break;
                    }
                    let _ = stream.set_nodelay(true);
                    let _ = stream.set_write_timeout(Some(Duration::from_millis(200)));
                    if let Ok(mut clients) = accepting.lock() {
                        clients.push(stream);
                    }
                }
            })?;
        Ok(Self {
            lines: Some(lines),
            port,
            last: None,
            shutdown,
            clients,
            accept_thread: Some(accept_thread),
            write_thread: Some(write_thread),
        })
    }

    /// Whether a snapshot is due.
    pub(crate) fn due(&mut self) -> bool {
        let now = Instant::now();
        if self
            .last
            .is_some_and(|last| now.duration_since(last) < INTERVAL)
        {
            return false;
        }
        self.last = Some(now);
        true
    }

    /// Send a snapshot to every client.
    pub(crate) fn send(&self, snapshot: &LiveSnapshot) {
        if let Some(lines) = &self.lines
            && let Ok(mut line) = serde_json::to_string(snapshot)
        {
            line.push('\n');
            // The writer still busy with the last one: this one is skipped.
            let _ = lines.try_send(line);
        }
    }
}

/// Write `line` to every client, dropping those that cannot take it. The writes go to
/// copies of the clients' sockets, outside the lock, so that meanwhile new clients can be
/// added and closing the link can shut the sockets (cutting a slow write short).
fn write_to_clients(clients: &Mutex<Vec<TcpStream>>, line: &[u8]) {
    let Some(copies) = clients
        .lock()
        .ok()
        .map(|c| c.iter().map(|c| c.try_clone().ok()).collect::<Vec<_>>())
    else {
        return;
    };
    let failed: Vec<bool> = copies
        .into_iter()
        .map(|copy| copy.is_none_or(|mut c| c.write_all(line).is_err()))
        .collect();
    if let Ok(mut clients) = clients.lock() {
        // Those added since are after the ones written to, and kept.
        let mut index = 0;
        clients.retain(|_| {
            let keep = !failed.get(index).copied().unwrap_or(false);
            index += 1;
            keep
        });
    }
}

impl Drop for LiveLink {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Release);
        // Wake the blocking `accept()` so the accept thread exits and releases the port.
        let addr = SocketAddr::from(([127, 0, 0, 1], self.port));
        let _ = TcpStream::connect_timeout(&addr, Duration::from_millis(200));
        if let Some(thread) = self.accept_thread.take() {
            let _ = thread.join();
        }
        // Close every client socket, which cuts off a write under way, then the writer's
        // channel, and let the writer finish.
        if let Ok(mut clients) = self.clients.lock() {
            for client in clients.drain(..) {
                let _ = client.shutdown(Shutdown::Both);
            }
        }
        self.lines.take();
        if let Some(thread) = self.write_thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    #[test]
    fn dropping_the_link_does_not_wait_on_a_slow_client() {
        let link = LiveLink::start(0).unwrap();
        let mut client = TcpStream::connect(("127.0.0.1", link.port)).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while link.clients.lock().unwrap().is_empty() {
            assert!(Instant::now() < deadline, "never accepted");
            std::thread::sleep(Duration::from_millis(5));
        }
        // An editor reading 64 KB every 50 ms: quick enough that no write times out, too
        // slow for 100 KB lines sent as fast as they come.
        let done = Arc::new(AtomicBool::new(false));
        let reading = done.clone();
        let reader = std::thread::spawn(move || {
            let mut buf = vec![0u8; 64 * 1024];
            while !reading.load(Ordering::Relaxed)
                && matches!(client.read(&mut buf), Ok(n) if n > 0)
            {
                std::thread::sleep(Duration::from_millis(50));
            }
        });
        let snapshot = LiveSnapshot {
            session: "x".repeat(100_000),
            ..Default::default()
        };
        for _ in 0..200 {
            link.send(&snapshot);
        }
        std::thread::sleep(Duration::from_millis(300));
        let started = Instant::now();
        drop(link);
        let took = started.elapsed();
        done.store(true, Ordering::Relaxed);
        reader.join().unwrap();
        assert!(took < Duration::from_secs(1), "the game waited {took:?}");
    }
}
