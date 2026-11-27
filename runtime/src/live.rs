//! The live link: a running game's engine reporting what it plays to an editor on the same
//! machine, read-only. The game turns it on ([`crate::AudioEngineHandle::enable_live_link`]);
//! the handle sends a [`LiveSnapshot`] as a line of JSON several times a second to every
//! client connected to `127.0.0.1` on its port. A thread writes to the clients, so a slow or
//! gone client never holds up the game.

use std::io::{self, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

pub use file_format::live::LiveSnapshot;

/// How often a snapshot goes out, at most.
const INTERVAL: Duration = Duration::from_millis(50);

/// The link's end in the handle.
pub(crate) struct LiveLink {
    lines: Option<mpsc::Sender<String>>,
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
        let (lines, receive) = mpsc::channel::<String>();
        let writing = clients.clone();
        let write_thread = std::thread::Builder::new()
            .name("live link write".into())
            .spawn(move || {
                for line in receive {
                    if let Ok(mut clients) = writing.lock() {
                        // A client that cannot take the line is gone.
                        clients.retain_mut(|c| c.write_all(line.as_bytes()).is_ok());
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
            let _ = lines.send(line);
        }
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
        // Close the writer's channel, let it finish, and close every client socket.
        self.lines.take();
        if let Some(thread) = self.write_thread.take() {
            let _ = thread.join();
        }
        if let Ok(mut clients) = self.clients.lock() {
            for client in clients.drain(..) {
                let _ = client.shutdown(Shutdown::Both);
            }
        }
    }
}
