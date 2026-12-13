//! The live link: an editor on this machine reads what the engine plays.

use std::io::{BufRead, BufReader};
use std::net::TcpStream;
use std::sync::Arc;
use std::time::{Duration, Instant};

use opentone_runtime::{AudioData, Clip, ElementType, EngineMessage, create_engine};

const SR: u32 = 48_000;

#[test]
fn a_connected_client_reads_what_the_engine_plays() {
    let (mut handle, mut engine) = create_engine(SR, 2);
    handle.send(EngineMessage::AddLayerToCue {
        bank_id: 0,
        cue_id: 0,
    });
    handle.send(EngineMessage::AddElementToCue {
        bank_id: 0,
        cue_id: 0,
        layer_id: 0,
        element_type: ElementType::Sequential,
        name: "Drums".into(),
        start_time_samples: 0,
        duration_samples: SR as u64,
    });
    let data = AudioData::new("kick", "kick.wav", SR, vec![vec![0.5; SR as usize]]).unwrap();
    handle.send(EngineMessage::AddClip {
        bank_id: 0,
        cue_id: 0,
        element_id: 0,
        clip: Clip::new(Arc::new(data), 0),
    });
    handle.set_parameter("tension", 0.25);
    let port = handle.enable_live_link(0).unwrap();
    assert_eq!(handle.enable_live_link(0).unwrap(), port, "once only");
    handle.send(EngineMessage::Play);

    let client = TcpStream::connect(("127.0.0.1", port)).unwrap();
    client
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut lines = BufReader::new(client);
    // Render and poll until a snapshot shows the music under way.
    let mut buf = vec![0.0f32; 512 * 2];
    let deadline = Instant::now() + Duration::from_secs(10);
    let snapshot = loop {
        assert!(Instant::now() < deadline, "no snapshot came");
        engine.process_block(&mut buf);
        handle.poll_events().for_each(drop);
        std::thread::sleep(Duration::from_millis(60));
        handle.poll_events().for_each(drop);
        let mut line = String::new();
        lines.read_line(&mut line).unwrap();
        let snapshot: opentone_format::live::LiveSnapshot = serde_json::from_str(&line).unwrap();
        if snapshot.voices.first().is_some_and(|v| v.playhead > 0) {
            break snapshot;
        }
    };
    let music = &snapshot.voices[0];
    assert_eq!(
        (music.bank.as_str(), music.cue.as_str()),
        ("Default Bank", "Default Cue")
    );
    assert!(music.playing);
    assert_eq!(snapshot.sample_rate, SR);
    assert!(
        snapshot.parameters.iter().all(|p| p.name != "tension"),
        "only parameters something reads or defines"
    );
    assert_eq!(snapshot.elements.len(), 1);
    assert_eq!(snapshot.elements[0].name, "Drums");
    assert_eq!(snapshot.elements[0].clips, ["kick"]);

    // A client that goes away does not trouble the engine.
    drop(lines);
    for _ in 0..5 {
        engine.process_block(&mut buf);
        handle.poll_events().for_each(drop);
        std::thread::sleep(Duration::from_millis(60));
    }
}

#[test]
fn dropping_the_handle_closes_live_link_clients_and_releases_the_port() {
    let (mut handle, mut engine) = create_engine(SR, 2);
    let port = handle.enable_live_link(0).unwrap();

    let client = TcpStream::connect(("127.0.0.1", port)).unwrap();
    client
        .set_read_timeout(Some(Duration::from_millis(60)))
        .unwrap();
    let mut lines = BufReader::new(client);

    // Render and poll until the client has been accepted and receives a snapshot (the
    // accept thread may take it in after the first poll).
    let mut buf = vec![0.0f32; 512 * 2];
    let mut line = String::new();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        assert!(Instant::now() < deadline, "no snapshot came");
        engine.process_block(&mut buf);
        handle.poll_events().for_each(drop);
        if lines.read_line(&mut line).is_ok_and(|n| n > 0) {
            break;
        }
    }
    lines
        .get_ref()
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();

    // Dropping the handle shuts down the accept & write threads, disconnects clients,
    // and frees the port immediately for reuse.
    drop(handle);

    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        line.clear();
        match lines.read_line(&mut line) {
            Ok(0) => break, // EOF
            Ok(_) => assert!(Instant::now() < deadline, "client never saw EOF"),
            Err(_) => break,
        }
    }

    let (mut second, _engine2) = create_engine(SR, 2);
    assert_eq!(
        second.enable_live_link(port).unwrap(),
        port,
        "port is immediately reusable after the previous handle drops"
    );
}
