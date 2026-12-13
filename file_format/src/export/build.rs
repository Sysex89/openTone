use crate::{
    behavior::{behavior_params, random_params, rescale_params},
    diagnostics::ExportDiagnostic,
    export::model::{
        RuntimeAssetRef, RuntimeBank, RuntimeBus, RuntimeClip, RuntimeCue, RuntimeCueRule,
        RuntimeEffect, RuntimeElement, RuntimeLayer, RuntimeParameter, RuntimePlaybackMode,
        RuntimeSession, RuntimeStateGroup, RuntimeVolumeCurve,
    },
    keys::{AssetKey, ClipKey, CueKey, ElementKey, hash_str},
    project::model::{
        CueJump, CueMarker, CueTempo, DEFAULT_BUS_NAME, ElementPlaybackMode, Project,
        default_project_buses,
    },
    version::CURRENT_EXPORT_VERSION,
};
use anyhow::{Result, anyhow};
use std::collections::HashSet;

pub struct ExportOptions {
    pub target_sample_rate: u32,
    pub include_debug_names: bool,
}
impl Default for ExportOptions {
    fn default() -> Self {
        Self {
            target_sample_rate: 48_000,
            include_debug_names: true,
        }
    }
}

pub struct ExportArtifact {
    pub session: RuntimeSession,
    pub diagnostics: Vec<ExportDiagnostic>,
}

/// Build the runtime representation of a project. Sample positions are converted from the
/// project's sample rate to `opts.target_sample_rate`. Asset paths are left as the project
/// has them; see [`crate::export::bundle`] for making the export self-contained.
pub fn build_export(project: &Project, opts: &ExportOptions) -> Result<ExportArtifact> {
    if project.session.sample_rate == 0 {
        return Err(anyhow!("Project sample rate is zero"));
    }
    // Every position would come out as zero.
    if opts.target_sample_rate == 0 {
        return Err(anyhow!("Export sample rate is zero"));
    }

    let mut diagnostics: Vec<ExportDiagnostic> = Vec::new();

    // 1. Asset collection (union of declared assets + clip references)
    let mut asset_paths: HashSet<String> = HashSet::new();
    for a in &project.assets {
        asset_paths.insert(a.path.clone());
    }
    for bank in &project.session.banks {
        for cue in &bank.cues {
            for layer in &cue.layers {
                for el in &layer.elements {
                    for clip in &el.clips {
                        asset_paths.insert(clip.asset_path.clone());
                    }
                }
            }
        }
    }
    let mut asset_refs: Vec<RuntimeAssetRef> = asset_paths
        .iter()
        .map(|p| RuntimeAssetRef {
            key: AssetKey::from_path(p),
            path: p.clone(),
            original_name: opts.include_debug_names.then(|| file_name(p)),
        })
        .collect();
    // Deterministic ordering
    asset_refs.sort_by_key(|a| a.key.0);

    // Mixer buses (seed defaults if an older project had none).
    let source_buses = if project.session.buses.is_empty() {
        default_project_buses()
    } else {
        project.session.buses.clone()
    };
    let buses: Vec<RuntimeBus> = source_buses
        .iter()
        .map(|b| RuntimeBus {
            name: b.name.clone(),
            volume: volume_or_unity(b.volume),
            mute: b.mute,
            ducks: b.ducks,
        })
        .collect();
    let bus_names: HashSet<&str> = buses.iter().map(|b| b.name.as_str()).collect();

    // 2. Banks & cues pass (assign keys & flatten cues)
    let mut runtime_banks: Vec<RuntimeBank> = Vec::new();
    let mut runtime_cues: Vec<RuntimeCue> = Vec::new();

    // Every cue's key by bank and cue name, for rules naming cues.
    let cue_key = |bank_index: usize, cue_index: usize, name: &str| {
        CueKey(hash_str(&format!("cue:{bank_index}:{cue_index}:{name}")))
    };
    let mut keys: std::collections::HashMap<(&String, &String), CueKey> =
        std::collections::HashMap::new();
    for (bank_index, bank) in project.session.banks.iter().enumerate() {
        for (cue_index, cue) in bank.cues.iter().enumerate() {
            keys.entry((&bank.name, &cue.name))
                .or_insert(cue_key(bank_index, cue_index, &cue.name));
        }
    }
    for (bank_index, bank) in project.session.banks.iter().enumerate() {
        let mut cue_keys: Vec<CueKey> = Vec::new();
        for (cue_index, cue) in bank.cues.iter().enumerate() {
            let cue_key = cue_key(bank_index, cue_index, &cue.name);
            let (layers, max_len, mut cue_diags) = build_layers_for_cue(
                cue,
                (bank_index, cue_index),
                project.session.sample_rate,
                opts,
            );
            diagnostics.append(&mut cue_diags);
            if layers.is_empty() {
                diagnostics.push(ExportDiagnostic::warning(
                    "EMPTY_CUE",
                    format!("Cue '{}' has no layers", cue.name),
                ));
            }
            let rates = (project.session.sample_rate, opts.target_sample_rate);
            let loop_start = cue.loop_start.map_or(0, |s| rescale(s, rates));
            let loop_end = cue
                .loop_end
                .map_or(max_len, |s| rescale(s, rates))
                .max(loop_start);
            // A loop with nothing in it (an empty cue, an end before the start) is no loop.
            let loop_enabled = cue.loop_enabled.unwrap_or(false) && loop_end > loop_start;
            let bus = if cue.bus.is_empty() {
                DEFAULT_BUS_NAME.to_string()
            } else {
                cue.bus.clone()
            };
            if !bus_names.contains(bus.as_str()) {
                diagnostics.push(ExportDiagnostic::warning(
                    "UNKNOWN_BUS",
                    format!(
                        "Cue '{} / {}' routes to unknown bus '{}'; playback will fall back to the first bus",
                        bank.name, cue.name, bus
                    ),
                ));
            }
            runtime_cues.push(RuntimeCue {
                key: cue_key,
                name: opts.include_debug_names.then(|| cue.name.clone()),
                layers,
                max_length_samples: max_len,
                loop_enabled,
                loop_start,
                loop_end,
                markers: cue
                    .markers
                    .iter()
                    .map(|m| CueMarker {
                        position: rescale(m.position, rates),
                        ..m.clone()
                    })
                    .collect(),
                tempo: cue
                    .tempo
                    .iter()
                    .map(|t| CueTempo {
                        position: rescale(t.position, rates),
                        ..t.clone()
                    })
                    .collect(),
                jumps: cue
                    .jumps
                    .iter()
                    .map(|j| CueJump {
                        start: rescale(j.start, rates),
                        end: rescale(j.end, rates),
                        ..j.clone()
                    })
                    .collect(),
                leave: cue.effective_leave(),
                enter: cue.effective_enter(),
                stinger: cue.stinger.clone(),
                rules: cue
                    .rules
                    .iter()
                    .filter_map(|rule| {
                        let from = format!("{} / {}", bank.name, cue.name);
                        let Some(&to) = keys.get(&(&rule.to.bank, &rule.to.cue)) else {
                            diagnostics.push(ExportDiagnostic::warning(
                                "RULE_TO_MISSING_CUE",
                                format!(
                                    "Cue {from} has a rule for changing to {}, which is not \
                                     there: the rule is left out",
                                    cue_ref(&rule.to)
                                ),
                            ));
                            return None;
                        };
                        let bridge = rule.bridge.as_ref().and_then(|b| {
                            let key = keys.get(&(&b.bank, &b.cue)).copied();
                            if key.is_none() {
                                diagnostics.push(ExportDiagnostic::warning(
                                    "BRIDGE_TO_MISSING_CUE",
                                    format!(
                                        "Cue {from} changes to {} through {}, which is not \
                                         there: it changes straight there",
                                        cue_ref(&rule.to),
                                        cue_ref(b)
                                    ),
                                ));
                            }
                            key
                        });
                        Some(RuntimeCueRule {
                            to,
                            leave: rule.leave.clone(),
                            enter: rule.enter.clone(),
                            bridge,
                        })
                    })
                    .collect(),
                bus,
                sfx: cue.sfx.clone(),
            });
            cue_keys.push(cue_key);
        }
        runtime_banks.push(RuntimeBank {
            name: opts.include_debug_names.then(|| bank.name.clone()),
            cue_keys,
            load_priority: bank.load_priority,
        });
    }

    // 3. Sample rate handling
    if project.session.sample_rate != opts.target_sample_rate {
        diagnostics.push(ExportDiagnostic::info(
            "SAMPLE_RATE_ADJUST",
            format!(
                "Project sample_rate={} differs from export target {}. Positions were converted.",
                project.session.sample_rate, opts.target_sample_rate
            ),
        ));
    }

    let mut parameters: Vec<RuntimeParameter> = project
        .session
        .parameters
        .iter()
        .map(|p| RuntimeParameter {
            name: p.name.clone(),
            default: p.default,
            min: p.min,
            max: p.max,
            rise: p.rise,
            fall: p.fall,
        })
        .collect();
    parameters.sort_by(|a, b| a.name.cmp(&b.name));
    parameters.dedup_by(|a, b| a.name == b.name);

    let state_groups = project
        .session
        .state_groups
        .iter()
        .map(|group| RuntimeStateGroup {
            name: group.name.clone(),
            voice: group.voice.clone(),
            states: group
                .states
                .iter()
                .map(|state| {
                    let cue = state.cue.as_ref().and_then(|c| {
                        let key = keys.get(&(&c.bank, &c.cue)).copied();
                        if key.is_none() {
                            diagnostics.push(ExportDiagnostic::warning(
                                "STATE_TO_MISSING_CUE",
                                format!(
                                    "State {} of group {} plays {}, which is not there: the \
                                     state plays no cue",
                                    state.name,
                                    group.name,
                                    cue_ref(c)
                                ),
                            ));
                        }
                        key
                    });
                    (state.name.clone(), cue)
                })
                .collect(),
        })
        .collect();

    let session = RuntimeSession {
        version: CURRENT_EXPORT_VERSION,
        sample_rate: opts.target_sample_rate,
        banks: runtime_banks,
        cues: runtime_cues,
        assets: asset_refs,
        master_volume: volume_or_unity(project.session.master_volume),
        fade_ms: project.session.fade_ms,
        parameters,
        duck: project.session.duck,
        parameter_labels: project.session.parameter_labels.clone(),
        state_groups,
        buses,
    };

    Ok(ExportArtifact {
        session,
        diagnostics,
    })
}

/// A cue reference as a message names it.
fn cue_ref(cue: &crate::project::model::CueRef) -> String {
    format!("{} / {}", cue.bank, cue.cue)
}

/// Convert a sample count from `rates.0` Hz to `rates.1` Hz (one too large to count at the
/// new rate is the largest there is).
fn rescale(samples: u64, rates: (u32, u32)) -> u64 {
    if rates.0 == rates.1 {
        samples
    } else {
        let scaled = samples as u128 * rates.1 as u128 / rates.0 as u128;
        u64::try_from(scaled).unwrap_or(u64::MAX)
    }
}

/// The cue's layers; `place` is the cue's (bank index, cue index), which with the layer's,
/// element's and clip's own indices keys each element and clip apart from those of any
/// other cue (a cue of the same name in another bank too).
fn build_layers_for_cue(
    cue: &crate::project::model::ProjectCue,
    place: (usize, usize),
    project_sample_rate: u32,
    opts: &ExportOptions,
) -> (Vec<RuntimeLayer>, u64, Vec<ExportDiagnostic>) {
    let rates = (project_sample_rate, opts.target_sample_rate);
    let mut diags = Vec::new();
    let mut layers_out = Vec::new();
    let mut cue_max_len: u64 = 0;
    for (layer_index, layer) in cue.layers.iter().enumerate() {
        let mut elements_out = Vec::new();
        for (el_index, element) in layer.elements.iter().enumerate() {
            // The name last: free text, it cannot be taken for the indices before it.
            let (bank_index, cue_index) = place;
            let el_key = ElementKey(hash_str(&format!(
                "el:{bank_index}:{cue_index}:{layer_index}:{el_index}:{}",
                element.name
            )));
            let element_start = rescale(element.start_time_samples, rates);
            let element_duration = rescale(element.duration_samples, rates);
            let mut clips_out = Vec::new();
            for (clip_index, clip) in element.clips.iter().enumerate() {
                let clip_key = ClipKey(hash_str(&format!(
                    "clip:{bank_index}:{cue_index}:{layer_index}:{el_index}:{clip_index}:{}",
                    clip.name
                )));
                let offset = rescale(clip.element_offset_samples, rates);
                let length = rescale(clip.length_samples, rates);
                let used_length = length.min(element_duration.saturating_sub(offset));
                if used_length < length {
                    diags.push(ExportDiagnostic::warning(
                        "CLIP_TRIMMED",
                        format!(
                            "Clip '{}' runs {} samples past the end of its element, which cuts \
                             it off there",
                            clip.name,
                            length - used_length
                        ),
                    ));
                }
                // A clip starting past its element's end plays nothing.
                if used_length > 0 {
                    let end = element_start
                        .saturating_add(offset)
                        .saturating_add(used_length);
                    cue_max_len = cue_max_len.max(end);
                }
                clips_out.push(RuntimeClip {
                    key: clip_key,
                    asset_key: AssetKey::from_path(&clip.asset_path),
                    element_offset_samples: offset,
                    source_offset_samples: rescale(clip.source_offset_samples, rates),
                    // The whole trimmed length, so a fade-out stays where it was; playback
                    // stops at the element's end regardless.
                    length_samples: length,
                    gain_db: if clip.silent {
                        f32::NEG_INFINITY
                    } else {
                        clip.gain_db.unwrap_or(0.0)
                    },
                    fade_in_samples: rescale(clip.fade_in_samples, rates),
                    fade_out_samples: rescale(clip.fade_out_samples, rates),
                    fade_curve: clip.fade_curve.unwrap_or_default(),
                });
            }
            if clips_out.is_empty() {
                diags.push(ExportDiagnostic::info(
                    "NO_CLIPS",
                    format!("Element '{}' has no clips", element.name),
                ));
            }
            let (behavior, mut params) = map_behavior(&element.behavior, &mut diags);
            if matches!(element.behavior, ElementPlaybackMode::Random) {
                params = element.random.as_ref().and_then(random_params);
            }
            if let Some(params) = &mut params {
                rescale_params(params, rates.0, rates.1);
            }
            elements_out.push(RuntimeElement {
                key: el_key,
                name: opts.include_debug_names.then(|| element.name.clone()),
                behavior,
                start_samples: element_start,
                duration_samples: element_duration,
                clips: clips_out,
                params,
            });
        }
        layers_out.push(RuntimeLayer {
            name: layer.name.clone().filter(|_| opts.include_debug_names),
            elements: elements_out,
            volume: volume_or_unity(layer.volume.unwrap_or(1.0)),
            pan: layer.pan.unwrap_or(0.0),
            mute: layer.mute.unwrap_or(false),
            solo: layer.solo.unwrap_or(false),
            volume_curve: layer.volume_curve.as_ref().map(|c| RuntimeVolumeCurve {
                parameter: c.parameter.clone(),
                points: c.points_db().collect(),
            }),
            effects: layer.effects.iter().map(RuntimeEffect::from).collect(),
        });
    }
    (layers_out, cue_max_len, diags)
}

fn map_behavior(
    src: &ElementPlaybackMode,
    diags: &mut Vec<ExportDiagnostic>,
) -> (RuntimePlaybackMode, Option<serde_json::Value>) {
    let params = behavior_params(src);
    let kind = match src {
        ElementPlaybackMode::Sequential => RuntimePlaybackMode::Sequential,
        ElementPlaybackMode::RoundRobin => RuntimePlaybackMode::RoundRobin,
        ElementPlaybackMode::Random => RuntimePlaybackMode::Random,
        ElementPlaybackMode::Crossfade(_) => RuntimePlaybackMode::Crossfade,
        ElementPlaybackMode::Conditional(spec) => {
            if spec.rules.is_empty() {
                diags.push(ExportDiagnostic::warning("EMPTY_CONDITIONAL_RULES", "Conditional element has no rules; it will be silent unless default_clip is set"));
            }
            RuntimePlaybackMode::Conditional
        }
        ElementPlaybackMode::Unknown => {
            diags.push(ExportDiagnostic::warning(
                "UNKNOWN_BEHAVIOR",
                "Unknown project behavior; defaulting to Sequential",
            ));
            RuntimePlaybackMode::Sequential
        }
    };
    (kind, params)
}

fn file_name(path: &str) -> String {
    std::path::Path::new(path)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(path)
        .to_string()
}

/// `volume` as a gain, not below silence; unity for one that is not a finite number (which
/// the export file could not hold, and which would leave the mix not a number).
fn volume_or_unity(volume: f32) -> f32 {
    if volume.is_finite() {
        volume.max(0.0)
    } else {
        1.0
    }
}
