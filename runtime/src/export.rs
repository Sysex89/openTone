//! Loading runtime exports (`.otex` files written by the editor) into a playable [`Session`].
//!
//! ```no_run
//! let mut engine = opentone_runtime::start_audio_engine();
//! let export = opentone_runtime::load_export("music.otex".as_ref(), &engine.loader()).unwrap();
//! let cue = export.cue("Level 1", "Theme").or(export.first_cue);
//! engine.replace_session(export.session, cue);
//! engine.send(opentone_runtime::EngineMessage::Play);
//! ```
//!
//! Loading reads and decodes the audio of every bank whose [`LoadPriority`] is `Essential`,
//! so do it off the UI thread for large exports ([`AssetLoader`] is cheap to clone and can be
//! used from any thread). The other banks arrive unloaded: `Background` banks load on their
//! own once the session is handed to the engine, `OnDemand` banks when the game sends
//! `EngineMessage::LoadBank` or selects one of their cues. A cue played before its bank's
//! audio has arrived plays silence where the audio is missing.

use std::collections::HashMap;
use std::path::Path;

use anyhow::{Context, Result};
use opentone_format::export::model::{RuntimePlaybackMode, RuntimeSession};
use opentone_format::export::serialize::deserialize_runtime;

use crate::assets::AssetLoader;
use crate::element::{Clip, Element, ElementType};
use crate::layer::Layer;
use crate::{Bank, BankId, Cue, CueId, LoadPriority, ParameterDef, Session};

/// A session built from an export.
pub struct LoadedExport {
    pub session: Session,
    /// The first cue of the first bank that has one.
    pub first_cue: Option<(BankId, CueId)>,
    /// Problems that did not stop the load (e.g. a missing audio file), one line each.
    pub warnings: Vec<String>,
}

impl LoadedExport {
    /// Find a cue by bank and cue name, as named in the editor. Needs an export written with
    /// names (the editor's default).
    pub fn cue(&self, bank_name: &str, cue_name: &str) -> Option<(BankId, CueId)> {
        let bank = self.session.find_bank_by_name(bank_name)?;
        Some((bank.id, bank.find_cue_by_name(cue_name)?.id))
    }
}

/// Read an `.otex` file and load its audio with `loader`. Relative audio paths are resolved
/// against the directory of the file.
pub fn load_export(path: &Path, loader: &AssetLoader) -> Result<LoadedExport> {
    let bytes = std::fs::read(path).with_context(|| format!("cannot read {}", path.display()))?;
    let export = deserialize_runtime(&bytes).with_context(|| path.display().to_string())?;
    let name = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let base_dir = path.parent().unwrap_or(Path::new(""));
    Ok(session_from_export(&export, &name, base_dir, loader))
}

/// Build a session from a decoded export, loading the audio of its `Essential` banks with
/// `loader`. Relative audio
/// paths are resolved against `base_dir`. Positions are rescaled from the export's sample
/// rate to the loader's (the engine's).
pub fn session_from_export(
    export: &RuntimeSession,
    name: &str,
    base_dir: &Path,
    loader: &AssetLoader,
) -> LoadedExport {
    let engine_rate = loader.sample_rate();
    let export_rate = if export.sample_rate == 0 {
        engine_rate
    } else {
        export.sample_rate
    };
    let scale = |samples: u64| -> u64 {
        if export_rate == engine_rate {
            samples
        } else {
            (samples as u128 * engine_rate as u128 / export_rate as u128) as u64
        }
    };
    let assets: HashMap<_, _> = export.assets.iter().map(|a| (a.key, a)).collect();
    let cues: HashMap<_, _> = export.cues.iter().map(|c| (c.key, c)).collect();
    let mut warnings = Vec::new();
    let mut first_cue = None;
    // Each cue's IDs by key, and the cues with rules, for the rules once every cue exists.
    let mut ids = HashMap::new();
    let mut with_rules = Vec::new();

    let mut session = Session::new(name.to_string());
    session.global_settings.sample_rate = engine_rate;
    session.global_settings.master_volume = crate::layer::volume_or(export.master_volume, 1.0);
    session.global_settings.fade_ms = export.fade_ms;
    session.global_settings.duck = export.duck.into();
    let buses: Vec<crate::Bus> = export
        .buses
        .iter()
        .enumerate()
        .map(|(i, b)| crate::Bus {
            id: i as crate::BusId,
            name: b.name.clone(),
            volume: crate::layer::volume_or(b.volume, 1.0),
            mute: b.mute,
            ducks: b.ducks,
        })
        .collect();
    session.set_buses(buses);
    session.parameter_labels = export
        .parameter_labels
        .iter()
        .map(|p| (p.name.clone(), p.labels.clone()))
        .collect();
    session.parameters = export
        .parameters
        .iter()
        .map(|p| {
            let def = ParameterDef::new(p.default, p.min, p.max).with_speed(p.rise, p.fall);
            (p.name.clone(), def)
        })
        .collect();
    for (bank_index, export_bank) in export.banks.iter().enumerate() {
        let bank_id = bank_index as BankId;
        let bank_name = export_bank
            .name
            .clone()
            .unwrap_or_else(|| format!("Bank {bank_index}"));
        let essential = export_bank.load_priority == LoadPriority::Essential;
        let mut bank = Bank::new(bank_id, bank_name.clone(), export_bank.load_priority);
        for (cue_index, cue_key) in export_bank.cue_keys.iter().enumerate() {
            let Some(export_cue) = cues.get(cue_key) else {
                warnings.push(format!("{bank_name}: cue {:016x} is missing", cue_key.0));
                continue;
            };
            let cue_id = cue_index as CueId;
            let cue_name = export_cue
                .name
                .clone()
                .unwrap_or_else(|| format!("{:016x}", cue_key.0));
            let mut cue = Cue::new(cue_id, cue_name.clone(), engine_rate);
            if !export_cue.bus.is_empty() {
                cue.bus = export_cue.bus.clone();
            }
            cue.sfx = (&export_cue.sfx).into();
            cue.loop_enabled = export_cue.loop_enabled;
            cue.loop_start = scale(export_cue.loop_start);
            cue.loop_end = scale(export_cue.loop_end);
            cue.set_timeline_from_file(
                &export_cue.markers,
                &export_cue.jumps,
                &export_cue.leave,
                &export_cue.enter,
                &export_cue.stinger,
                scale,
            );
            cue.set_tempo_from_file(&export_cue.tempo, scale);
            for (layer_index, export_layer) in export_cue.layers.iter().enumerate() {
                let layer_id = cue.next_layer_id();
                let layer_name = export_layer
                    .name
                    .clone()
                    .unwrap_or_else(|| format!("Layer {layer_index}"));
                let mut layer = Layer::new(layer_id, layer_name);
                layer.volume = crate::layer::volume_or(export_layer.volume, 1.0);
                layer.pan = export_layer.pan.clamp(-1.0, 1.0);
                layer.mute = export_layer.mute;
                layer.solo = export_layer.solo;
                layer.volume_curve = export_layer.volume_curve.as_ref().map(|c| {
                    crate::VolumeCurve::new(c.parameter.clone(), c.points.iter().copied())
                });
                layer.effects = export_layer
                    .effects
                    .iter()
                    .map(|e| crate::Effect::from_file(&e.to_track_effect()))
                    .collect();
                for (element_index, export_element) in export_layer.elements.iter().enumerate() {
                    let element_id = cue.next_element_id();
                    let mut element = Element::new(
                        element_id,
                        layer_id,
                        element_type(export_element.behavior),
                        export_element
                            .name
                            .clone()
                            .unwrap_or_else(|| format!("Element {element_index}")),
                        scale(export_element.start_samples),
                        scale(export_element.duration_samples),
                    );
                    let mut params = export_element.params.clone();
                    if let Some(params) = &mut params {
                        opentone_format::behavior::rescale_params(params, export_rate, engine_rate);
                    }
                    element.set_behavior_params(params);
                    for export_clip in &export_element.clips {
                        let offset = scale(export_clip.element_offset_samples);
                        let length = scale(export_clip.length_samples);
                        let (mut clip, warning) = match assets.get(&export_clip.asset_key) {
                            None => (
                                Clip::missing(
                                    "",
                                    format!("{:016x}", export_clip.asset_key.0),
                                    offset,
                                    length,
                                ),
                                Some("audio file is not listed in the export".to_string()),
                            ),
                            Some(asset) => {
                                // Absolute paths stay as they are.
                                let path = base_dir.join(&asset.path);
                                let path = path.to_string_lossy();
                                let name = asset.original_name.clone().unwrap_or_else(|| {
                                    Path::new(&asset.path)
                                        .file_name()
                                        .map_or(path.to_string(), |n| {
                                            n.to_string_lossy().into_owned()
                                        })
                                });
                                if essential {
                                    match loader.clip(&path, offset) {
                                        // The loader names the clip after its file, which
                                        // in a bundle is the asset hash.
                                        Ok(mut clip) => {
                                            clip.name = name;
                                            (clip, None)
                                        }
                                        Err(e) => (
                                            Clip::missing(path, name, offset, length),
                                            Some(format!("{e:#}")),
                                        ),
                                    }
                                } else {
                                    // Keeps its place and length until the bank is loaded.
                                    (Clip::missing(path, name, offset, length), None)
                                }
                            }
                        };
                        if let Some(err) = warning {
                            warnings.push(format!("{bank_name} / {cue_name}: {err}"));
                        }
                        clip.id = cue.next_clip_id();
                        clip.element_id = element_id;
                        clip.set_gain_db(export_clip.gain_db);
                        clip.set_trim(scale(export_clip.source_offset_samples), length);
                        clip.set_fades(
                            scale(export_clip.fade_in_samples),
                            scale(export_clip.fade_out_samples),
                        );
                        clip.fade_curve = match export_clip.fade_curve {
                            opentone_format::project::model::FadeCurve::Linear => {
                                crate::CrossfadeCurve::Linear
                            }
                            opentone_format::project::model::FadeCurve::EqualPower => {
                                crate::CrossfadeCurve::EqualPower
                            }
                        };
                        element.add_clip(clip);
                    }
                    layer.add_element(element);
                }
                cue.layers.push(layer);
            }
            first_cue.get_or_insert((bank_id, cue_id));
            ids.insert(*cue_key, (bank_id, cue_id));
            if !export_cue.rules.is_empty() {
                with_rules.push(((bank_id, cue_id), &export_cue.rules));
            }
            bank.add_cue(cue);
        }
        session.add_bank(bank);
        if essential {
            let _ = session.load_bank(bank_id);
        }
    }
    for ((bank_id, cue_id), rules) in with_rules {
        let rules = rules
            .iter()
            .filter_map(|r| {
                crate::CueRule::from_file(
                    &r.to,
                    r.leave.as_ref(),
                    r.enter.as_ref(),
                    r.bridge.as_ref(),
                    |key| ids.get(key).copied(),
                )
            })
            .collect();
        if let Some(cue) = session
            .get_bank_mut(bank_id)
            .and_then(|b| b.get_cue_mut(cue_id))
        {
            cue.rules = rules;
        }
    }
    session.state_groups = export
        .state_groups
        .iter()
        .map(|group| crate::StateGroup {
            name: group.name.clone(),
            voice: (&group.voice).into(),
            states: group
                .states
                .iter()
                .map(|(name, cue)| crate::NamedState {
                    name: name.clone(),
                    cue: cue.and_then(|key| ids.get(&key).copied()),
                })
                .collect(),
        })
        .collect();
    LoadedExport {
        session,
        first_cue,
        warnings,
    }
}

fn element_type(mode: RuntimePlaybackMode) -> ElementType {
    match mode {
        RuntimePlaybackMode::Sequential => ElementType::Sequential,
        RuntimePlaybackMode::RoundRobin => ElementType::RoundRobin,
        RuntimePlaybackMode::Random => ElementType::Random,
        RuntimePlaybackMode::Crossfade => ElementType::Crossfade,
        RuntimePlaybackMode::Conditional => ElementType::Conditional,
    }
}
