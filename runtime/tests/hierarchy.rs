//! The editable model: sessions, banks, cues, layers, elements.

use runtime::bank::bank::{Bank, LoadPriority};
use runtime::cue::cue::Cue;
use runtime::element::element::{Element, ElementType};
use runtime::layer::layer::Layer;
use runtime::session::session::Session;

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
