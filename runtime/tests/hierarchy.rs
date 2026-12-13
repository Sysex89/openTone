//! The editable model: sessions, banks, cues, layers, elements.

use opentone_runtime::bank::bank::{Bank, LoadPriority};
use opentone_runtime::cue::cue::Cue;
use opentone_runtime::element::element::{Element, ElementType};
use opentone_runtime::layer::layer::Layer;
use opentone_runtime::session::session::Session;

// ---------- Session & Bank ----------

#[test]
fn session_bank_management() {
    let mut session = Session::new("TestSession".into());
    let bank = Bank::new(1, "MainBank".into(), LoadPriority::OnDemand);
    session.add_bank(bank);
    assert!(
        session.get_bank(1).is_some(),
        "Bank should be retrievable after add"
    );
    assert!(!session.is_bank_loaded(1));
    session.load_bank(1).expect("load bank");
    assert!(session.is_bank_loaded(1));
    session.unload_bank(1).expect("unload bank");
    assert!(!session.is_bank_loaded(1));
}

// ---------- Bank & Cue ----------

#[test]
fn bank_cue_management() {
    let mut bank = Bank::new(7, "Effects".into(), LoadPriority::OnDemand);
    let cue = Cue::new(100, "Explosion".into(), 48_000);
    bank.add_cue(cue);
    assert!(bank.find_cue_by_name("Explosion").is_some());
    let removed = bank.remove_cue(100).expect("remove cue");
    assert_eq!(removed.name, "Explosion");
    assert!(bank.get_cue(100).is_none());
}

// ---------- Cue, Layer, Element duration propagation ----------

#[test]
fn cue_duration_propagates_from_layers() {
    let mut cue = Cue::new(200, "Music".into(), 48_000);
    // Layer 1 with one element ending at 1000
    let mut layer1 = Layer::new(0, "Layer1".into());
    let el1 = Element::new(
        0,
        layer1.id,
        ElementType::Sequential,
        "Intro".into(),
        0,
        1000,
    );
    layer1.add_element(el1);
    cue.add_layer(layer1);
    // Layer 2 with element ending at 1500 (dominant duration)
    let mut layer2 = Layer::new(0, "Layer2".into());
    let el2 = Element::new(
        0,
        layer2.id,
        ElementType::Sequential,
        "Loop".into(),
        200,
        1300,
    ); // end = 1500
    layer2.add_element(el2);
    cue.add_layer(layer2);
    assert_eq!(cue.duration_samples(), 1500);
}

#[test]
fn the_beat_horizon_covers_jump_regions_and_never_overflows() {
    let mut cue = Cue::new(0, "c".into(), 48_000);
    let mut layer = Layer::new(0, "l".into());
    layer.add_element(Element::new(
        0,
        0,
        ElementType::Sequential,
        "e".into(),
        0,
        1000,
    ));
    cue.add_layer(layer);
    cue.jumps.push(opentone_runtime::Jump::new(0, 5000, 9000));
    assert_eq!(cue.beat_horizon(), 9001, "past the jump region");

    let mut layer = Layer::new(1, "far".into());
    layer.add_element(Element::new(
        1,
        1,
        ElementType::Sequential,
        "far".into(),
        u64::MAX - 10,
        100,
    ));
    assert_eq!(layer.duration_samples(), u64::MAX);
    cue.add_layer(layer);
    assert_eq!(cue.beat_horizon(), u64::MAX);
}

#[test]
fn a_name_shared_by_several_finds_the_first() {
    let mut session = Session::new("s".into());
    for id in (0..32).rev() {
        let mut bank = Bank::new(id, "Same".into(), LoadPriority::OnDemand);
        for cue_id in (0..32).rev() {
            bank.add_cue(Cue::new(cue_id, "Twin".into(), 48_000));
        }
        session.add_bank(bank);
    }
    let bank = session.find_bank_by_name("Same").unwrap();
    assert_eq!(bank.id, 0);
    assert_eq!(bank.find_cue_by_name("Twin").unwrap().id, 0);
}
