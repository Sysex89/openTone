//! `start_audio_engine` must never panic, and the engine must keep serving the editor even
//! when no audio output can be opened (e.g. headless CI or a machine without sound hardware).

use std::time::{Duration, Instant};

use runtime::engine::UIEvent;
use runtime::{EngineMessage, LoadPriority, start_audio_engine};

/// Pop events until `pred` matches one or `timeout` passes. Returns every event seen.
fn wait_for(
    handle: &mut runtime::AudioEngineHandle,
    timeout: Duration,
    mut pred: impl FnMut(&UIEvent) -> bool,
) -> (bool, Vec<UIEvent>) {
    let deadline = Instant::now() + timeout;
    let mut seen = Vec::new();
    while Instant::now() < deadline {
        while let Some(ev) = handle.receiver.pop() {
            let hit = pred(&ev);
            seen.push(ev);
            if hit {
                return (true, seen);
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    (false, seen)
}

#[test]
fn engine_starts_and_serves_edits_with_or_without_a_device() {
    let mut handle = start_audio_engine();
    assert!(handle.sample_rate > 0);

    let mut all = Vec::new();
    let (got_session, seen) = wait_for(&mut handle, Duration::from_secs(5), |ev| {
        matches!(ev, UIEvent::SessionUpdated(_))
    });
    all.extend(seen);
    assert!(got_session, "initial SessionUpdated never arrived");

    // The engine must still process messages: a structural edit produces a new snapshot.
    handle.send(EngineMessage::CreateBank {
        name: "Probe".into(),
        load_priority: LoadPriority::OnDemand,
    });
    let (created, seen) = wait_for(&mut handle, Duration::from_secs(5), |ev| match ev {
        UIEvent::SessionUpdated(s) => s.banks.iter().any(|b| b.name == "Probe"),
        _ => false,
    });
    all.extend(seen);
    assert!(created, "engine stopped processing messages");

    // And the transport still advances in real time (silently, if there is no device).
    handle.send(EngineMessage::Play);
    let (advanced, seen) = wait_for(
        &mut handle,
        Duration::from_secs(5),
        |ev| matches!(ev, UIEvent::UpdatePlayhead(p) if *p > 0),
    );
    all.extend(seen);
    assert!(advanced, "playhead never advanced");
    handle.send(EngineMessage::Stop);

    let fallback = all.iter().find_map(|ev| match ev {
        UIEvent::OutputUnavailable(reason) => Some(reason.as_str()),
        _ => None,
    });
    eprintln!(
        "audio output: {}",
        fallback.map_or("device in use".to_string(), |r| format!(
            "unavailable ({r})"
        ))
    );
}
