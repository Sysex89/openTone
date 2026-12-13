//! The editor's end of a game's live link: a thread reading the game's snapshots (one JSON
//! line each) from `127.0.0.1`, keeping the newest for the Game panel and the timeline.

use std::io::{BufRead, BufReader, Read};
use std::net::{SocketAddr, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use opentone_format::live::LiveSnapshot;

/// Port the editor offers to connect to, unless told otherwise.
pub const DEFAULT_PORT: u16 = 7400;

/// Longest line read as a snapshot; longer ones are dropped.
const MAX_LINE: u64 = 16 << 20;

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
                // Bytes, not text: a read that times out may stop inside a character.
                let mut line = Vec::new();
                // Dropping a line too long to be a snapshot, up to its end.
                let mut skipping = false;
                while !stopping.load(Ordering::Relaxed) {
                    let room = MAX_LINE - line.len() as u64;
                    match (&mut reader).take(room).read_until(b'\n', &mut line) {
                        Ok(0) => break, // the game closed the link
                        Ok(_) => {
                            if line.last() == Some(&b'\n') {
                                if !skipping
                                    && let Ok(snapshot) = serde_json::from_slice(&line)
                                    && let Ok(mut latest) = into.lock()
                                {
                                    *latest = Some(snapshot);
                                }
                                skipping = false;
                                line.clear();
                            } else if line.len() as u64 >= MAX_LINE {
                                skipping = true;
                                line.clear();
                            }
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

/// What the connected game's music is doing on the cue on show.
#[derive(Debug, Clone)]
pub struct GameView {
    /// Its playhead, at the editor's rate.
    pub playhead: u64,
    /// What its elements chose: element name, clip names.
    pub chosen: Vec<(String, Vec<String>)>,
}

/// The game's music, if it plays the cue named `bank` / `cue`: its playhead (at `rate`) and
/// what its elements chose, by element name. Nothing once the game has gone, though its
/// last snapshot is kept.
pub fn game_on_cue(
    state: &crate::state::DawState,
    bank: &str,
    cue: &str,
    rate: u32,
) -> Option<GameView> {
    let snapshot = state
        .live
        .as_ref()
        .filter(|live| live.is_connected())?
        .snapshot()?;
    let music = snapshot.voices.iter().find(|v| v.voice == 0)?;
    if music.bank != bank || music.cue != cue {
        return None;
    }
    let playhead =
        (music.playhead as u128 * rate as u128 / snapshot.sample_rate.max(1) as u128) as u64;
    let chosen = snapshot
        .elements
        .into_iter()
        .map(|e| (e.name, e.clips))
        .collect();
    Some(GameView { playhead, chosen })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::net::TcpListener;
    use std::time::Instant;

    fn wait_for(client: &LiveClient, pred: impl Fn(&LiveClient) -> bool) -> bool {
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if pred(client) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        false
    }

    #[test]
    fn a_character_split_across_a_pause_does_not_drop_the_link() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let client = LiveClient::connect(port).unwrap();
        let (mut game, _) = listener.accept().unwrap();
        let snapshot = LiveSnapshot {
            session: "Café".into(),
            ..Default::default()
        };
        let mut line = serde_json::to_vec(&snapshot).unwrap();
        line.push(b'\n');
        // Stop inside the two bytes of "é", for longer than the client's read timeout.
        let split = line.windows(2).position(|w| w == "é".as_bytes()).unwrap() + 1;
        game.write_all(&line[..split]).unwrap();
        game.flush().unwrap();
        std::thread::sleep(Duration::from_millis(500));
        game.write_all(&line[split..]).unwrap();
        assert!(wait_for(&client, |c| c.snapshot().is_some()));
        assert_eq!(client.snapshot().unwrap().session, "Café");
        assert!(client.is_connected());
    }

    #[test]
    fn a_line_too_long_is_dropped_and_the_next_read() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let client = LiveClient::connect(port).unwrap();
        let (mut game, _) = listener.accept().unwrap();
        let junk = vec![b'x'; MAX_LINE as usize + 10];
        game.write_all(&junk).unwrap();
        game.write_all(b"\n").unwrap();
        let mut line = serde_json::to_vec(&LiveSnapshot {
            session: "next".into(),
            ..Default::default()
        })
        .unwrap();
        line.push(b'\n');
        game.write_all(&line).unwrap();
        assert!(wait_for(&client, |c| c.snapshot().is_some()));
        assert_eq!(client.snapshot().unwrap().session, "next");
    }

    #[test]
    fn a_game_that_has_gone_plays_no_cue() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let mut state = crate::state::DawState::new(48_000);
        state.live = Some(LiveClient::connect(port).unwrap());
        let (mut game, _) = listener.accept().unwrap();
        let mut line = serde_json::to_vec(&LiveSnapshot {
            sample_rate: 48_000,
            voices: vec![opentone_format::live::LiveVoice {
                voice: 0,
                bank: "B".into(),
                cue: "C".into(),
                playhead: 480,
                playing: true,
            }],
            ..Default::default()
        })
        .unwrap();
        line.push(b'\n');
        game.write_all(&line).unwrap();
        let client = state.live.as_ref().unwrap();
        assert!(wait_for(client, |c| c.snapshot().is_some()));
        assert_eq!(game_on_cue(&state, "B", "C", 48_000).unwrap().playhead, 480);

        drop(game);
        assert!(wait_for(state.live.as_ref().unwrap(), |c| !c.is_connected()));
        assert!(game_on_cue(&state, "B", "C", 48_000).is_none());
    }
}
