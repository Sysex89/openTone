//! The live link: a running game's engine reporting what it plays to an editor on the same
//! machine, read-only. The game turns it on ([`crate::AudioEngineHandle::enable_live_link`]);
//! the handle sends a [`LiveSnapshot`] as a line of JSON several times a second to every
//! client connected to `127.0.0.1` on its port. A thread writes to the clients, so a slow or
//! gone client never holds up the game.

use std::io::{self, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub use file_format::live::LiveSnapshot;

/// How often a snapshot goes out, at most.
const INTERVAL: Duration = Duration::from_millis(50);

/// The link's end in the handle.
pub(crate) struct LiveLink {
    lines: mpsc::Sender<String>,
    pub(crate) port: u16,
    last: Option<Instant>,
}

impl LiveLink {
    /// Listen on `127.0.0.1:port` (0: a free port).
    pub(crate) fn start(port: u16) -> io::Result<Self> {
        let listener = TcpListener::bind(("127.0.0.1", port))?;
        let port = listener.local_addr()?.port();
        let clients: Arc<Mutex<Vec<TcpStream>>> = Arc::default();
        let accepting = clients.clone();
        std::thread::Builder::new()
            .name("live link accept".into())
            .spawn(move || {
                for stream in listener.incoming().flatten() {
                    let _ = stream.set_nodelay(true);
                    let _ = stream.set_write_timeout(Some(Duration::from_millis(200)));
                    if let Ok(mut clients) = accepting.lock() {
                        clients.push(stream);
                    }
                }
            })?;
        let (lines, receive) = mpsc::channel::<String>();
        std::thread::Builder::new()
            .name("live link write".into())
            .spawn(move || {
                for line in receive {
                    if let Ok(mut clients) = clients.lock() {
                        // A client that cannot take the line is gone.
                        clients.retain_mut(|c| c.write_all(line.as_bytes()).is_ok());
                    }
                }
            })?;
        Ok(Self {
            lines,
            port,
            last: None,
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
        if let Ok(mut line) = serde_json::to_string(snapshot) {
            line.push('\n');
            let _ = self.lines.send(line);
        }
    }
}
