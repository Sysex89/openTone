//! The editor's end of a game's live link: a thread reading the game's snapshots (one JSON
//! line each) from `127.0.0.1`, keeping the newest for the Game panel and the timeline.

use std::io::{BufRead, BufReader};
use std::net::{SocketAddr, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use file_format::live::LiveSnapshot;

/// Port the editor offers to connect to, unless told otherwise.
pub const DEFAULT_PORT: u16 = 7400;

/// A connection to a running game's live link.
pub struct LiveClient {
    pub port: u16,
    latest: Arc<Mutex<Option<LiveSnapshot>>>,
    stop: Arc<AtomicBool>,
    open: Arc<AtomicBool>,
}

impl std::fmt::Debug for LiveClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LiveClient")
            .field("port", &self.port)
            .field("connected", &self.is_connected())
            .finish()
    }
}

impl LiveClient {
    /// Connect to the game listening on `127.0.0.1:port`.
    pub fn connect(port: u16) -> std::io::Result<Self> {
        let address = SocketAddr::from(([127, 0, 0, 1], port));
        let stream = TcpStream::connect_timeout(&address, Duration::from_secs(1))?;
        stream.set_read_timeout(Some(Duration::from_millis(200)))?;
        let latest: Arc<Mutex<Option<LiveSnapshot>>> = Arc::default();
        let stop = Arc::new(AtomicBool::new(false));
        let open = Arc::new(AtomicBool::new(true));
        let (into, stopping, still_open) = (latest.clone(), stop.clone(), open.clone());
        std::thread::Builder::new()
            .name("live link client".into())
            .spawn(move || {
                let mut reader = BufReader::new(stream);
                let mut line = String::new();
                while !stopping.load(Ordering::Relaxed) {
                    match reader.read_line(&mut line) {
                        Ok(0) => break, // the game closed the link
                        Ok(_) => {
                            if let Ok(snapshot) = serde_json::from_str(&line)
                                && let Ok(mut latest) = into.lock()
                            {
                                *latest = Some(snapshot);
                            }
                            line.clear();
                        }
                        // Timed out waiting: look at `stop` and read on. A partial line read
                        // so far stays in `line`.
                        Err(e)
                            if matches!(
                                e.kind(),
                                std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                            ) => {}
                        Err(_) => break,
                    }
                }
                still_open.store(false, Ordering::Relaxed);
            })?;
        Ok(Self {
            port,
            latest,
            stop,
            open,
        })
    }

    /// The newest snapshot the game sent, if any yet.
    pub fn snapshot(&self) -> Option<LiveSnapshot> {
        self.latest.lock().ok().and_then(|l| l.clone())
    }

    /// Whether the link is still open (the game may have quit).
    pub fn is_connected(&self) -> bool {
        self.open.load(Ordering::Relaxed)
    }
}

impl Drop for LiveClient {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}
