use std::collections::BTreeMap;
use std::path::PathBuf;

use crate::state::DawState;
use opentone_format::behavior::{
    behavior_from_params, behavior_params, random_params, random_spec, rescale_params,
};
use opentone_format::project::model::*;
use opentone_runtime::element::Element;
use opentone_runtime::layer::Layer;
use opentone_runtime::{Bank, BankId, Clip, Cue, CueId, ElementType, ParameterDef, Session};

fn element_type_name(t: ElementType) -> &'static str {
    match t {
        ElementType::Sequential => "Sequential",
        ElementType::RoundRobin => "RoundRobin",
        ElementType::Random => "Random",
        ElementType::Conditional => "Conditional",
        ElementType::Crossfade => "Crossfade",
    }
}

/// The engine's curve for a clip fade shape in a file.
pub fn fade_curve(curve: FadeCurve) -> opentone_runtime::CrossfadeCurve {
    match curve {
        FadeCurve::Linear => opentone_runtime::CrossfadeCurve::Linear,
        FadeCurve::EqualPower => opentone_runtime::CrossfadeCurve::EqualPower,
    }
}

fn element_type_for(mode: &ElementPlaybackMode) -> ElementType {
    match mode {
        ElementPlaybackMode::Sequential | ElementPlaybackMode::Unknown => ElementType::Sequential,
        ElementPlaybackMode::RoundRobin => ElementType::RoundRobin,
        ElementPlaybackMode::Random => ElementType::Random,
        ElementPlaybackMode::Crossfade(_) => ElementType::Crossfade,
        ElementPlaybackMode::Conditional(_) => ElementType::Conditional,
    }
}

/// Build a Project object snapshot from current DawState / SessionInfo.
/// Cue `key` named by its bank and its own name, as files name cues.
fn cue_ref(session: &opentone_runtime::SessionInfo, key: (BankId, CueId)) -> Option<CueRef> {
    let bank = session.banks.iter().find(|b| b.id == key.0)?;
    let cue = bank.cue_infos.iter().find(|c| c.id == key.1)?;
    Some(CueRef {
        bank: bank.name.clone(),
        cue: cue.name.clone(),
    })
}

/// Returns None if no session loaded yet.
pub fn build_project_from_state(state: &DawState) -> Option<Project> {
    let session_info = state.session.as_ref()?;
    let mut banks: Vec<ProjectBank> = Vec::new();
    // Links renumbered from 0 in the order they are met, so files keep small IDs.
    let mut links: Vec<u64> = Vec::new();
    let mut link_number = |link: u64| -> u64 {
        match links.iter().position(|&l| l == link) {
            Some(i) => i as u64,
            None => {
                links.push(link);
                links.len() as u64 - 1
            }
        }
    };
    for b in &session_info.banks {
        let mut cues = Vec::new();
        for c in &b.cue_infos {
            let mut layers = Vec::new();
            for l in &c.layers {
                let mut elements = Vec::new();
                for e in &l.elements {
                    let clips = e
                        .clips
                        .iter()
                        .map(|clip| ProjectClip {
                            name: clip.name.clone(),
                            asset_path: clip.asset_id.clone(),
                            element_offset_samples: clip.element_offset_samples,
                            length_samples: clip.length_samples,
                            gain_db: (clip.gain_db.is_finite() && clip.gain_db != 0.0)
                                .then_some(clip.gain_db),
                            silent: clip.gain_db == f32::NEG_INFINITY,
                            source_offset_samples: clip.source_offset_samples,
                            fade_in_samples: clip.fade_in_samples,
                            fade_out_samples: clip.fade_out_samples,
                            fade_curve: match clip.fade_curve {
                                opentone_runtime::CrossfadeCurve::Linear => None,
                                opentone_runtime::CrossfadeCurve::EqualPower => {
                                    Some(FadeCurve::EqualPower)
                                }
                            },
                        })
                        .collect();
                    elements.push(ProjectElement {
                        name: e.name.clone(),
                        behavior: behavior_from_params(
                            element_type_name(e.element_type),
                            e.behavior_params.as_ref(),
                        ),
                        start_time_samples: e.start_time_samples,
                        duration_samples: e.duration_samples,
                        clips,
                        random: (e.element_type == ElementType::Random)
                            .then(|| random_spec(e.behavior_params.as_ref()))
                            .flatten(),
                        link: e.link.map(&mut link_number),
                    });
                }
                layers.push(ProjectLayer {
                    name: Some(l.name.clone()),
                    elements,
                    volume: Some(l.volume),
                    pan: Some(l.pan),
                    mute: Some(l.mute),
                    solo: Some(l.solo),
                    volume_curve: l.volume_curve.as_ref().map(|c| {
                        ProjectVolumeCurve::new(c.parameter.clone(), c.points().iter().copied())
                    }),
                    effects: l
                        .effects
                        .iter()
                        .map(opentone_runtime::Effect::to_file)
                        .collect(),
                });
            }
            cues.push(ProjectCue {
                name: c.name.clone(),
                layers,
                loop_enabled: Some(c.loop_enabled),
                loop_start: Some(c.loop_start),
                loop_end: Some(c.loop_end),
                markers: c
                    .markers
                    .iter()
                    .map(opentone_runtime::Marker::to_file)
                    .collect(),
                jumps: c
                    .jumps
                    .iter()
                    .map(opentone_runtime::Jump::to_file)
                    .collect(),
                tempo: c
                    .tempo
                    .iter()
                    .map(opentone_runtime::TempoMarker::to_file)
                    .collect(),
                bus: c.bus.clone(),
                sfx: (&c.sfx).into(),
                exit: Default::default(),
                entry: Default::default(),
                leave: (&c.leave).into(),
                enter: (&c.enter).into(),
                stinger: (&c.stinger).into(),
                rules: c
                    .rules
                    .iter()
                    .filter_map(|rule| {
                        Some(ProjectCueRule {
                            to: cue_ref(session_info, rule.to)?,
                            leave: rule.leave.as_ref().map(Into::into),
                            enter: rule.enter.as_ref().map(Into::into),
                            bridge: rule.bridge.and_then(|b| cue_ref(session_info, b)),
                        })
                    })
                    .collect(),
            });
        }
        banks.push(ProjectBank {
            name: b.name.clone(),
            cues,
            load_priority: b.load_priority,
        });
    }
    let ui_state = UiState {
        last_selected_cue: state.current_cue().map(|c| c.name.clone()),
        last_selected_bank: state
            .current_cue()
            .and(state.current_bank())
            .map(|b| b.name.clone()),
        zoom: Some(state.viewport.zoom),
        snap_enabled: Some(state.snap_enabled),
        snap_interval_samples: Some(state.snap_interval_samples),
        parameter_values: parameter_values(session_info),
    };
    let metadata = Some(ProjectMetadata {
        title: Some(session_info.name.clone()),
        version: Some(env!("CARGO_PKG_VERSION").to_string()),
        author: None,
        description: None,
        created_date: None,
        modified_date: None,
        tags: None,
    });
    let project = Project {
        version: opentone_format::CURRENT_PROJECT_VERSION,
        session: ProjectSession {
            sample_rate: state.sample_rate,
            banks,
            parameters: session_info
                .parameters
                .iter()
                .filter_map(|p| {
                    let def = p.definition?;
                    Some(ProjectParameter {
                        name: p.name.clone(),
                        default: def.default,
                        min: def.min,
                        max: def.max,
                        rise: def.rise,
                        fall: def.fall,
                    })
                })
                .collect(),
            master_volume: session_info.global_settings.master_volume,
            fade_ms: session_info.global_settings.fade_ms,
            duck: session_info.global_settings.duck.into(),
            parameter_labels: session_info
                .parameters
                .iter()
                .filter(|p| !p.labels.is_empty())
                .map(|p| ParameterLabels {
                    name: p.name.clone(),
                    labels: p.labels.clone(),
                })
                .collect(),
            state_groups: session_info
                .state_groups
                .iter()
                .map(|group| ProjectStateGroup {
                    name: group.name.clone(),
                    voice: (&group.voice).into(),
                    states: group
                        .states
                        .iter()
                        .map(|state| ProjectNamedState {
                            name: state.name.clone(),
                            cue: state.cue.and_then(|key| cue_ref(session_info, key)),
                        })
                        .collect(),
                })
                .collect(),
            buses: session_info
                .buses
                .iter()
                .map(|b| ProjectBus {
                    name: b.name.clone(),
                    volume: b.volume,
                    mute: b.mute,
                    ducks: b.ducks,
                })
                .collect(),
        },
        ui_state: Some(ui_state),
        metadata,
        assets: state
            .imported_assets
            .iter()
            .cloned()
            .map(|path| ProjectAsset { path })
            .collect(),
        extras: None,
    };
    Some(project)
}

/// The parameter values set in the editor, as saved with the project.
pub fn parameter_values(session: &opentone_runtime::SessionInfo) -> BTreeMap<String, f32> {
    session
        .parameters
        .iter()
        .filter(|p| p.is_set)
        .map(|p| (p.name.clone(), p.value))
        .collect()
}

/// A project holding only bank `bank_id` of the current session: the contents of a bank file
/// (`.rgxbank`), which has the same format as a project file.
pub fn build_bank_project(state: &DawState, bank_id: BankId) -> Option<Project> {
    // Placed as in the session, which the project is built from.
    let session = state.session.as_ref()?;
    let index = session.banks.iter().position(|b| b.id == bank_id)?;
    let mut project = build_project_from_state(state)?;
    let bank = project.session.banks.swap_remove(index);
    let mut assets: Vec<String> = Vec::new();
    for clip in bank
        .cues
        .iter()
        .flat_map(|c| c.layers.iter())
        .flat_map(|l| l.elements.iter())
        .flat_map(|e| e.clips.iter())
    {
        if !assets.contains(&clip.asset_path) {
            assets.push(clip.asset_path.clone());
        }
    }
    // The definitions and labels of the parameters it reads come with it.
    let read = parameters_read(&bank);
    project
        .session
        .parameters
        .retain(|p| read.contains(p.name.as_str()));
    project
        .session
        .parameter_labels
        .retain(|l| read.contains(l.name.as_str()));
    project.session.state_groups.clear();
    project.session.banks = vec![bank];
    project.assets = assets
        .into_iter()
        .map(|path| ProjectAsset { path })
        .collect();
    project.ui_state = None;
    project.metadata = None;
    Some(project)
}

/// The parameters a bank of a project reads: in jump conditions, track volume curves,
/// effect settings that follow one, and conditional rules.
fn parameters_read(bank: &ProjectBank) -> std::collections::HashSet<&str> {
    let mut read = std::collections::HashSet::new();
    for cue in &bank.cues {
        read.extend(
            cue.jumps
                .iter()
                .filter_map(|j| j.condition.as_ref())
                .map(|c| c.key.as_str()),
        );
        for layer in &cue.layers {
            read.extend(layer.volume_curve.iter().map(|c| c.parameter.as_str()));
            read.extend(
                layer
                    .effects
                    .iter()
                    .flat_map(|e| e.follow.iter())
                    .map(|f| f.parameter.as_str()),
            );
            for element in &layer.elements {
                if let ElementPlaybackMode::Conditional(spec) = &element.behavior {
                    read.extend(spec.rules.iter().filter_map(|rule| match &rule.predicate {
                        ConditionPredicate::ExternalParamCmp { key, .. } => Some(key.as_str()),
                        _ => None,
                    }));
                }
            }
        }
    }
    read
}

/// A project file and the session built from it, ready to hand to the engine.
pub struct ProjectLoad {
    pub project: Project,
    pub loaded: LoadedSession,
}

/// Result of turning a saved project into a runtime session.
pub struct LoadedSession {
    pub session: Session,
    pub active_cue: Option<(BankId, CueId)>,
    /// Non-fatal problems (e.g. missing audio files), one line each.
    pub warnings: Vec<String>,
}

/// Build a runtime [`Session`] from a project. `build_clip(path, element_offset)` loads audio
/// and builds a clip at the engine rate (normally `AssetLoader::clip`). Loading audio takes a
/// while, so the editor runs this on a background thread and hands the result to the engine
/// with `replace_session`.
///
/// Sample positions are stored at the project's sample rate and rescaled to `engine_rate`.
pub fn build_session_from_project(
    project: &Project,
    engine_rate: u32,
    path: Option<PathBuf>,
    mut build_clip: impl FnMut(&str, u64) -> anyhow::Result<Clip>,
) -> LoadedSession {
    let project_rate = if project.session.sample_rate == 0 {
        engine_rate
    } else {
        project.session.sample_rate
    };
    let rates = Rates {
        project: project_rate,
        engine: engine_rate,
    };
    let mut warnings = Vec::new();
    let mut session = session_settings(project, engine_rate, path);

    let ui_state = project.ui_state.as_ref();
    let wanted_cue = ui_state.and_then(|u| u.last_selected_cue.clone());
    // Older files name no bank: the first cue of the name, in any bank, is taken.
    let wanted_bank = ui_state.and_then(|u| u.last_selected_bank.clone());
    let mut active_cue: Option<(BankId, CueId)> = None;
    let mut first_cue: Option<(BankId, CueId)> = None;

    for (bank_index, pbank) in project.session.banks.iter().enumerate() {
        let bank_id = bank_index as BankId;
        // The editor loads every bank; the priority is for games.
        let mut bank = Bank::new(bank_id, pbank.name.clone(), pbank.load_priority);
        for (cue_index, pcue) in pbank.cues.iter().enumerate() {
            let cue_id = cue_index as CueId;
            let mut cue = Cue::new(cue_id, pcue.name.clone(), engine_rate);
            if !pcue.bus.is_empty() {
                cue.bus = pcue.bus.clone();
            }
            cue.sfx = (&pcue.sfx).into();
            cue.loop_enabled = pcue.loop_enabled.unwrap_or(false);
            cue.loop_start = rates.scale(pcue.loop_start.unwrap_or(0));
            cue.loop_end = rates.scale(pcue.loop_end.unwrap_or(0));
            let scale = |samples| rates.scale(samples);
            cue.set_timeline_from_file(
                &pcue.markers,
                &pcue.jumps,
                &pcue.effective_leave(),
                &pcue.effective_enter(),
                &pcue.stinger,
                scale,
            );
            cue.set_tempo_from_file(&pcue.tempo, scale);
            for (layer_index, player) in pcue.layers.iter().enumerate() {
                let mut place = ClipPlace {
                    bank: &pbank.name,
                    cue: &pcue.name,
                    build_clip: &mut build_clip,
                    warnings: &mut warnings,
                };
                let layer = layer_from_file(
                    &mut cue,
                    &mut session,
                    player,
                    layer_index,
                    rates,
                    &mut place,
                );
                cue.layers.push(layer);
            }
            first_cue.get_or_insert((bank_id, cue_id));
            let wanted = wanted_cue.as_deref() == Some(pcue.name.as_str())
                && wanted_bank.as_ref().is_none_or(|bank| *bank == pbank.name);
            if active_cue.is_none() && wanted {
                active_cue = Some((bank_id, cue_id));
            }
            bank.add_cue(cue);
        }
        session.add_bank(bank);
        let _ = session.load_bank(bank_id);
    }
    resolve_cue_references(project, &mut session);

    LoadedSession {
        session,
        active_cue: active_cue.or(first_cue),
        warnings,
    }
}

/// The project's rate and the engine's, to rescale sample positions saved at the one to
/// the other.
#[derive(Clone, Copy)]
struct Rates {
    project: u32,
    engine: u32,
}

impl Rates {
    fn scale(self, samples: u64) -> u64 {
        if self.project == self.engine {
            samples
        } else {
            (samples as u128 * self.engine as u128 / self.project as u128) as u64
        }
    }
}

/// Where clips being read go, and how they are made: the bank and cue (for warnings), the
/// caller's clip builder, and the warnings so far.
struct ClipPlace<'a, F> {
    bank: &'a str,
    cue: &'a str,
    build_clip: &'a mut F,
    warnings: &'a mut Vec<String>,
}

/// An empty session with the project's settings: title, rate, volume, fades, ducking,
/// parameter definitions and labels, and its file.
fn session_settings(project: &Project, engine_rate: u32, path: Option<PathBuf>) -> Session {
    let title = project
        .metadata
        .as_ref()
        .and_then(|m| m.title.clone())
        .unwrap_or_else(|| "Untitled".to_string());
    let mut session = Session::new(title);
    session.global_settings.sample_rate = engine_rate;
    session.global_settings.master_volume =
        opentone_runtime::volume_or(project.session.master_volume, 1.0);
    session.global_settings.fade_ms = project.session.fade_ms;
    session.global_settings.duck = project.session.duck.into();
    let buses: Vec<opentone_runtime::Bus> = project
        .session
        .buses
        .iter()
        .enumerate()
        .map(|(i, b)| opentone_runtime::Bus {
            id: i as opentone_runtime::BusId,
            name: b.name.clone(),
            volume: opentone_runtime::volume_or(b.volume, 1.0),
            mute: b.mute,
            ducks: b.ducks,
        })
        .collect();
    session.set_buses(buses);
    session.parameter_labels = project
        .session
        .parameter_labels
        .iter()
        .map(|p| (p.name.clone(), p.labels.clone()))
        .collect();
    session.project_path = path;
    session.parameters = project
        .session
        .parameters
        .iter()
        .map(|p| {
            let def = ParameterDef::new(p.default, p.min, p.max).with_speed(p.rise, p.fall);
            (p.name.clone(), def)
        })
        .collect();
    session
}

/// A layer of `cue` as the file holds it: its mix, volume curve and effects, and its
/// elements with their clips. Link IDs read raise `session.next_link_id` past them.
fn layer_from_file<F: FnMut(&str, u64) -> anyhow::Result<Clip>>(
    cue: &mut Cue,
    session: &mut Session,
    player: &ProjectLayer,
    layer_index: usize,
    rates: Rates,
    place: &mut ClipPlace<'_, F>,
) -> Layer {
    let layer_id = cue.next_layer_id();
    let name = player
        .name
        .clone()
        .unwrap_or_else(|| format!("Layer {layer_index}"));
    let mut layer = Layer::new(layer_id, name);
    layer.volume = opentone_runtime::volume_or(player.volume.unwrap_or(1.0), 1.0);
    layer.pan = player.pan.unwrap_or(0.0);
    layer.mute = player.mute.unwrap_or(false);
    layer.solo = player.solo.unwrap_or(false);
    layer.volume_curve = player
        .volume_curve
        .as_ref()
        .map(|c| opentone_runtime::VolumeCurve::new(c.parameter.clone(), c.points_db()));
    layer.effects = player
        .effects
        .iter()
        .map(opentone_runtime::Effect::from_file)
        .collect();
    for pel in &player.elements {
        let element = element_from_file(cue, layer_id, pel, rates, place);
        if let Some(link) = pel.link {
            session.next_link_id = session.next_link_id.max(link.saturating_add(1));
        }
        layer.add_element(element);
    }
    layer
}

/// An element as the file holds it, its behavior settings rescaled to the engine's rate.
fn element_from_file<F: FnMut(&str, u64) -> anyhow::Result<Clip>>(
    cue: &mut Cue,
    layer_id: u64,
    pel: &ProjectElement,
    rates: Rates,
    place: &mut ClipPlace<'_, F>,
) -> Element {
    let element_id = cue.next_element_id();
    let mut element = Element::new(
        element_id,
        layer_id,
        element_type_for(&pel.behavior),
        pel.name.clone(),
        rates.scale(pel.start_time_samples),
        rates.scale(pel.duration_samples),
    );
    let params = if matches!(pel.behavior, ElementPlaybackMode::Random) {
        pel.random.as_ref().and_then(random_params)
    } else {
        let mut params = behavior_params(&pel.behavior);
        if let Some(params) = &mut params {
            rescale_params(params, rates.project, rates.engine);
        }
        params
    };
    element.set_behavior_params(params);
    element.link = pel.link;
    for pclip in &pel.clips {
        let mut clip = clip_from_file(pclip, &pel.name, rates, place);
        clip.id = cue.next_clip_id();
        clip.element_id = element_id;
        element.add_clip(clip);
    }
    element
}

/// A clip as the file holds it, with its audio if it can be read. A file that cannot be
/// read keeps its clip as a silent placeholder, so saving does not lose it and it can be
/// relinked; the reason goes to the warnings.
fn clip_from_file<F: FnMut(&str, u64) -> anyhow::Result<Clip>>(
    pclip: &ProjectClip,
    element_name: &str,
    rates: Rates,
    place: &mut ClipPlace<'_, F>,
) -> Clip {
    let offset = rates.scale(pclip.element_offset_samples);
    let mut clip = (place.build_clip)(&pclip.asset_path, offset).unwrap_or_else(|e| {
        place.warnings.push(format!(
            "{} / {} / {element_name}: {e}",
            place.bank, place.cue
        ));
        Clip::missing(
            &pclip.asset_path,
            &pclip.name,
            offset,
            rates.scale(pclip.length_samples),
        )
    });
    clip.set_gain_db(if pclip.silent {
        f32::NEG_INFINITY
    } else {
        pclip.gain_db.unwrap_or(0.0)
    });
    clip.set_trim(
        rates.scale(pclip.source_offset_samples),
        rates.scale(pclip.length_samples),
    );
    clip.set_fades(
        rates.scale(pclip.fade_in_samples),
        rates.scale(pclip.fade_out_samples),
    );
    clip.fade_curve = fade_curve(pclip.fade_curve.unwrap_or_default());
    clip
}

/// The cues' rules and the state groups, whose cues the file names: taken once every cue
/// exists. A bank or cue name shared by several finds the first.
fn resolve_cue_references(project: &Project, session: &mut Session) {
    let find = |session: &Session, r: &CueRef| {
        let bank = session.find_bank_by_name(&r.bank)?;
        Some((bank.id, bank.find_cue_by_name(&r.cue)?.id))
    };
    let mut rules = Vec::new();
    for (bank_index, pbank) in project.session.banks.iter().enumerate() {
        for (cue_index, pcue) in pbank.cues.iter().enumerate() {
            let found: Vec<opentone_runtime::CueRule> = pcue
                .rules
                .iter()
                .filter_map(|r| {
                    opentone_runtime::CueRule::from_file(
                        &r.to,
                        r.leave.as_ref(),
                        r.enter.as_ref(),
                        r.bridge.as_ref(),
                        |c| find(session, c),
                    )
                })
                .collect();
            if !found.is_empty() {
                rules.push(((bank_index as BankId, cue_index as CueId), found));
            }
        }
    }
    let state_groups = project
        .session
        .state_groups
        .iter()
        .map(|group| opentone_runtime::StateGroup {
            name: group.name.clone(),
            voice: (&group.voice).into(),
            states: group
                .states
                .iter()
                .map(|state| opentone_runtime::NamedState {
                    name: state.name.clone(),
                    cue: state.cue.as_ref().and_then(|c| find(session, c)),
                })
                .collect(),
        })
        .collect();
    session.state_groups = state_groups;
    for ((bank_id, cue_id), found) in rules {
        if let Some(cue) = session
            .get_bank_mut(bank_id)
            .and_then(|b| b.get_cue_mut(cue_id))
        {
            cue.rules = found;
        }
    }
}

/// Rewrite every asset and clip path in `project` that sits inside `root` into a portable
/// `/`-separated path relative to `root`. Paths outside `root` (or already relative) are left
/// as they are. A relative `root` (the empty folder of a bare file name, say) is taken from
/// the current directory.
pub fn rebase_project_paths_relative(project: &mut Project, root: &std::path::Path) {
    let root = if root.is_relative() {
        let Ok(here) = std::env::current_dir() else {
            return;
        };
        here.join(root)
    } else {
        root.to_path_buf()
    };
    let rewrite = |raw: &mut String| {
        let path = std::path::Path::new(raw.as_str());
        if path.is_absolute()
            && let Ok(rel) = path.strip_prefix(&root)
        {
            let parts: Vec<String> = rel
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect();
            *raw = parts.join("/");
        }
    };
    for asset in &mut project.assets {
        rewrite(&mut asset.path);
    }
    for bank in &mut project.session.banks {
        for cue in &mut bank.cues {
            for layer in &mut cue.layers {
                for element in &mut layer.elements {
                    for clip in &mut element.clips {
                        rewrite(&mut clip.asset_path);
                    }
                }
            }
        }
    }
}

/// Resolve every relative asset and clip path in `project` against `root`, so the engine can
/// open the files on disk. Already-absolute paths are left as they are, and so are empty ones
/// (naming no file, they would name the root folder).
pub fn resolve_project_paths(project: &mut Project, root: &std::path::Path) {
    let resolve = |raw: &mut String| {
        let path = std::path::Path::new(raw.as_str());
        if !raw.is_empty() && path.is_relative() {
            let joined = raw
                .split('/')
                .fold(root.to_path_buf(), |acc, part| acc.join(part));
            *raw = joined.to_string_lossy().into_owned();
        }
    };
    for asset in &mut project.assets {
        resolve(&mut asset.path);
    }
    for bank in &mut project.session.banks {
        for cue in &mut bank.cues {
            for layer in &mut cue.layers {
                for element in &mut layer.elements {
                    for clip in &mut element.clips {
                        resolve(&mut clip.asset_path);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opentone_runtime::SessionInfo;

    const ENGINE_RATE: u32 = 48_000;

    /// Write a short stereo WAV and return its path.
    fn temp_wav(name: &str, rate: u32, frames: usize) -> String {
        let dir = std::env::temp_dir().join(format!("regxis_daw_test_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(name);
        let spec = hound::WavSpec {
            channels: 2,
            sample_rate: rate,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut w = hound::WavWriter::create(&path, spec).unwrap();
        for i in 0..frames * 2 {
            w.write_sample(((i % 100) as i16) * 100).unwrap();
        }
        w.finalize().unwrap();
        path.to_string_lossy().into_owned()
    }

    fn clip_builder(engine_rate: u32) -> impl FnMut(&str, u64) -> anyhow::Result<Clip> {
        let loader = opentone_runtime::AssetLoader::new(engine_rate);
        move |path, offset| loader.clip(path, offset)
    }

    fn sample_project(wav: &str, clip_len: u64) -> Project {
        let behaviors = vec![
            ElementPlaybackMode::Sequential,
            ElementPlaybackMode::RoundRobin,
            ElementPlaybackMode::Random,
            ElementPlaybackMode::Crossfade(CrossfadeSpec {
                curve: Some("Linear".into()),
            }),
            ElementPlaybackMode::Conditional(ConditionalSpec {
                strategy: ConditionStrategy::FirstMatch,
                default_clip: Some(0),
                rules: vec![
                    ConditionRule {
                        predicate: ConditionPredicate::LoopCountModulo {
                            modulo: 2,
                            equals: 1,
                        },
                        target_clip: 0,
                        weight: None,
                        priority: Some(1),
                    },
                    ConditionRule {
                        predicate: ConditionPredicate::ExternalParamCmp {
                            key: "tension".into(),
                            op: CmpOp::Ge,
                            value: 0.5,
                        },
                        target_clip: 0,
                        weight: None,
                        priority: None,
                    },
                ],
                switch: Default::default(),
            }),
        ];
        let elements = behaviors
            .into_iter()
            .enumerate()
            .map(|(i, behavior)| ProjectElement {
                random: None,
                link: None,
                name: format!("E{i}"),
                behavior,
                start_time_samples: i as u64 * 48_000,
                duration_samples: 24_000,
                clips: vec![ProjectClip {
                    name: std::path::Path::new(wav)
                        .file_name()
                        .unwrap()
                        .to_string_lossy()
                        .into_owned(),
                    asset_path: wav.into(),
                    element_offset_samples: 480,
                    length_samples: clip_len,
                    gain_db: Some(-6.0),
                    silent: false,
                    source_offset_samples: 0,
                    fade_in_samples: 0,
                    fade_out_samples: 0,
                    fade_curve: None,
                }],
            })
            .collect();
        Project {
            version: opentone_format::CURRENT_PROJECT_VERSION,
            session: ProjectSession {
                sample_rate: ENGINE_RATE,
                master_volume: 1.0,
                fade_ms: 100,
                buses: default_project_buses(),
                banks: vec![
                    ProjectBank {
                        name: "Music".into(),
                        load_priority: opentone_format::LoadPriority::Essential,
                        cues: vec![ProjectCue {
                            tempo: Vec::new(),
                            bus: default_bus_name(),
                            sfx: Default::default(),
                            name: "Intro".into(),
                            layers: vec![ProjectLayer {
                                effects: Vec::new(),
                                name: Some("Drums".into()),
                                elements,
                                volume: Some(0.5),
                                pan: Some(-0.25),
                                mute: Some(false),
                                solo: Some(true),
                                volume_curve: Some(ProjectVolumeCurve::new(
                                    "tension",
                                    [(-1.0, f32::NEG_INFINITY), (1.0, -3.0)],
                                )),
                            }],
                            loop_enabled: Some(true),
                            loop_start: Some(1000),
                            loop_end: Some(96_000),
                            markers: vec![CueMarker {
                                name: "exit".into(),
                                position: 24_000,
                            }],
                            jumps: vec![CueJump {
                                start: 0,
                                end: 24_000,
                                condition: None,
                                at: JumpAt::NextMarker { named: None },
                                to: JumpTo::Marker("exit".into()),
                            }],
                            exit: Default::default(),
                            entry: Default::default(),
                            leave: CueLeave {
                                exit: ExitAt::NextMarker {
                                    named: Some("exit".into()),
                                },
                                fade_out_ms: Some(250),
                                fade_out_curve: FadeCurve::EqualPower,
                                tail_ms: 500,
                            },
                            enter: CueEnter {
                                entry: EnterAt::Marker("exit".into()),
                                pickup_from: Some("exit".into()),
                                fade_in_ms: 30,
                                fade_in_curve: FadeCurve::Linear,
                            },
                            stinger: CueStinger {
                                at: StingerAt::NextMarker { named: None },
                                not_within_ms: 400,
                            },
                            rules: vec![ProjectCueRule {
                                to: CueRef {
                                    bank: "SFX".into(),
                                    cue: "Hit".into(),
                                },
                                leave: None,
                                enter: Some(CueEnter::default()),
                                bridge: None,
                            }],
                        }],
                    },
                    ProjectBank {
                        name: "SFX".into(),
                        load_priority: opentone_format::LoadPriority::Essential,
                        cues: vec![ProjectCue {
                            tempo: Vec::new(),
                            bus: "SFX".into(),
                            sfx: Default::default(),
                            name: "Hit".into(),
                            layers: vec![],
                            loop_enabled: Some(false),
                            loop_start: Some(0),
                            loop_end: Some(0),
                            markers: Vec::new(),
                            jumps: Vec::new(),
                            exit: Default::default(),
                            entry: Default::default(),
                            leave: Default::default(),
                            enter: Default::default(),
                            stinger: Default::default(),
                            rules: Vec::new(),
                        }],
                    },
                ],
                parameters: vec![
                    ProjectParameter {
                        name: "calm".into(),
                        default: 1.0,
                        min: 0.0,
                        max: 1.0,
                        rise: 0.0,
                        fall: 0.0,
                    },
                    ProjectParameter {
                        name: "tension".into(),
                        default: 0.25,
                        min: -1.0,
                        max: 1.0,
                        rise: 0.0,
                        fall: 0.0,
                    },
                ],
                duck: DuckingSettings {
                    depth_db: -10.0,
                    attack_ms: 100,
                    release_ms: 500,
                },
                parameter_labels: vec![ParameterLabels {
                    name: "tension".into(),
                    labels: vec![("calm".into(), -1.0), ("tense".into(), 1.0)],
                }],
                state_groups: vec![ProjectStateGroup {
                    name: "Music".into(),
                    voice: StateVoiceFile::Music,
                    states: vec![
                        ProjectNamedState {
                            name: "explore".into(),
                            cue: Some(CueRef {
                                bank: "Music".into(),
                                cue: "Intro".into(),
                            }),
                        },
                        ProjectNamedState {
                            name: "silence".into(),
                            cue: None,
                        },
                    ],
                }],
            },
            ui_state: Some(UiState {
                last_selected_cue: Some("Hit".into()),
                last_selected_bank: Some("SFX".into()),
                zoom: Some(100.0),
                snap_enabled: Some(true),
                snap_interval_samples: Some(4800),
                parameter_values: Default::default(),
            }),
            metadata: Some(ProjectMetadata {
                title: Some("Demo".into()),
                version: Some(env!("CARGO_PKG_VERSION").into()),
                author: None,
                description: None,
                created_date: None,
                modified_date: None,
                tags: None,
            }),
            assets: vec![ProjectAsset { path: wav.into() }],
            extras: None,
        }
    }

    fn state_from_session(session: &Session, active: Option<(BankId, CueId)>) -> DawState {
        let mut info = SessionInfo::from(session);
        info.active_cue = active;
        // Filled in by the engine otherwise: here only the definitions.
        info.parameters = session
            .parameters
            .iter()
            .map(|(name, def)| opentone_runtime::ParameterInfo {
                name: name.clone(),
                value: def.default,
                is_set: false,
                definition: Some(*def),
                is_read: false,
                labels: session
                    .parameter_labels
                    .get(name)
                    .cloned()
                    .unwrap_or_default(),
            })
            .collect();
        let mut state = DawState::new(ENGINE_RATE);
        state.update_session(info);
        state
    }

    #[test]
    fn a_silenced_clip_stays_silent_through_save_and_load() {
        let wav = temp_wav("silent.wav", ENGINE_RATE, 4800);
        let mut project = sample_project(&wav, 4800);
        let first = &mut project.session.banks[0].cues[0].layers[0].elements[0].clips[0];
        first.gain_db = None;
        first.silent = true;
        let loaded =
            build_session_from_project(&project, ENGINE_RATE, None, clip_builder(ENGINE_RATE));
        let clip = &loaded
            .session
            .get_bank(0)
            .unwrap()
            .get_cue(0)
            .unwrap()
            .layers[0]
            .elements[0]
            .clips[0];
        assert_eq!(clip.gain_db(), f32::NEG_INFINITY, "loaded silent");

        // Saved as JSON (which has no infinity) and read back: still silent.
        let state = state_from_session(&loaded.session, loaded.active_cue);
        let saved = build_project_from_state(&state).unwrap();
        let mut bytes = Vec::new();
        opentone_format::project::save::save_project_to_writer(&mut bytes, &saved).unwrap();
        let text = String::from_utf8(bytes).unwrap();
        assert!(text.contains("\"silent\": true"), "{text}");
        let reread =
            opentone_format::project::load::load_project_from_reader(text.as_bytes()).unwrap();
        let clips: Vec<bool> = reread.session.banks[0].cues[0].layers[0]
            .elements
            .iter()
            .flat_map(|e| e.clips.iter().map(|c| c.silent))
            .collect();
        assert_eq!(
            clips.iter().filter(|&&s| s).count(),
            1,
            "only that clip: {clips:?}"
        );
        let reloaded =
            build_session_from_project(&reread, ENGINE_RATE, None, clip_builder(ENGINE_RATE));
        let clip = &reloaded
            .session
            .get_bank(0)
            .unwrap()
            .get_cue(0)
            .unwrap()
            .layers[0]
            .elements[0]
            .clips[0];
        assert_eq!(clip.gain_db(), f32::NEG_INFINITY, "reloaded silent");
    }

    #[test]
    fn project_round_trips_through_runtime_session() {
        let wav = temp_wav("roundtrip.wav", ENGINE_RATE, 4800);
        let mut original = sample_project(&wav, 4000);
        // Clips play part of their file, with fades.
        for clip in original
            .session
            .banks
            .iter_mut()
            .flat_map(|b| b.cues.iter_mut())
            .flat_map(|c| c.layers.iter_mut())
            .flat_map(|l| l.elements.iter_mut())
            .flat_map(|e| e.clips.iter_mut())
        {
            clip.source_offset_samples = 100;
            clip.fade_in_samples = 200;
            clip.fade_out_samples = 300;
            clip.fade_curve = Some(FadeCurve::EqualPower);
        }
        // A tempo map, effects, Random settings and links.
        let cue = &mut original.session.banks[0].cues[0];
        cue.tempo = vec![CueTempo {
            position: 4800,
            bpm: 92.5,
            beats_per_bar: 5,
            beat_unit: 8,
        }];
        cue.layers[0].effects = vec![TrackEffect {
            kind: EffectSpec::Eq3 {
                low_db: 3.0,
                mid_db: -2.5,
                mid_hz: 1500.0,
                high_db: 1.0,
            },
            enabled: false,
            follow: vec![EffectFollow {
                setting: "high_db".into(),
                parameter: "tension".into(),
                points: vec![(-1.0, -6.0), (1.0, 6.0)],
            }],
        }];
        for (i, element) in cue.layers[0].elements.iter_mut().enumerate() {
            if matches!(element.behavior, ElementPlaybackMode::Random) {
                element.random = Some(RandomSpec {
                    shuffle: true,
                    avoid_last: Some(2),
                    weights: vec![4.0],
                    remember: true,
                });
            }
            if i < 2 {
                element.link = Some(0);
            }
        }
        let loaded =
            build_session_from_project(&original, ENGINE_RATE, None, clip_builder(ENGINE_RATE));
        assert_eq!(
            loaded.session.next_link_id, 1,
            "new links do not reuse loaded ones"
        );
        assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
        assert_eq!(
            loaded.active_cue,
            Some((1, 0)),
            "last selected cue is restored"
        );

        let mut state = state_from_session(&loaded.session, loaded.active_cue);
        state.imported_assets = vec![wav.clone()];
        state.viewport.zoom = 100.0;
        state.snap_interval_samples = 4800;
        let saved = build_project_from_state(&state).unwrap();

        // gain_db goes through linear gain and back; compare with a tolerance, then exactly.
        let mut saved_norm = saved.clone();
        for bank in &mut saved_norm.session.banks {
            for cue in &mut bank.cues {
                for layer in &mut cue.layers {
                    for el in &mut layer.elements {
                        for clip in &mut el.clips {
                            let g = clip.gain_db.unwrap();
                            assert!((g + 6.0).abs() < 1e-4, "gain {g}");
                            clip.gain_db = Some(-6.0);
                        }
                    }
                }
            }
        }
        assert_eq!(
            format!("{:?}", original.session),
            format!("{:?}", saved_norm.session)
        );
        assert_eq!(
            format!("{:?}", original.ui_state),
            format!("{:?}", saved_norm.ui_state)
        );
    }

    #[test]
    fn positions_are_rescaled_to_engine_rate() {
        let wav = temp_wav("rescale.wav", 44_100, 4410);
        let mut project = sample_project(&wav, 4410);
        project.session.sample_rate = 44_100;
        project.session.banks[0].cues[0].layers[0].elements[1].start_time_samples = 44_100;
        let loaded =
            build_session_from_project(&project, ENGINE_RATE, None, clip_builder(ENGINE_RATE));
        let cue = loaded.session.get_bank(0).unwrap().get_cue(0).unwrap();
        assert_eq!(cue.loop_end, 96_000 * 48_000 / 44_100);
        let el = &cue.layers[0].elements[1];
        assert_eq!(el.start_time_samples, 48_000, "one second stays one second");
        assert_eq!(
            el.clips[0].len_samples(),
            4800,
            "clip length is reported at the engine rate"
        );
    }

    #[test]
    fn a_bank_file_holds_one_bank_and_its_assets() {
        let wav = temp_wav("bankfile.wav", ENGINE_RATE, 480);
        let project = sample_project(&wav, 480);
        let loaded =
            build_session_from_project(&project, ENGINE_RATE, None, clip_builder(ENGINE_RATE));
        let mut state = state_from_session(&loaded.session, loaded.active_cue);
        state.imported_assets = vec![wav.clone(), "/unused/other.wav".into()];

        let music = build_bank_project(&state, 0).unwrap();
        assert_eq!(music.session.banks.len(), 1);
        assert_eq!(music.session.banks[0].name, "Music");
        assert_eq!(music.assets.len(), 1, "only the audio the bank uses");
        assert_eq!(music.assets[0].path, wav);
        let names = |p: &Project| -> Vec<String> {
            p.session
                .parameters
                .iter()
                .map(|p| p.name.clone())
                .collect()
        };
        assert_eq!(names(&music), ["tension"], "the definitions its rules read");
        let sfx = build_bank_project(&state, 1).unwrap();
        assert_eq!(sfx.session.banks[0].name, "SFX");
        assert!(sfx.assets.is_empty());
        assert!(names(&sfx).is_empty());
        assert!(build_bank_project(&state, 9).is_none());

        // The file loads back as a session with that one bank.
        let mut bytes = Vec::new();
        opentone_format::project::save::save_project_to_writer(&mut bytes, &music).unwrap();
        let reread = opentone_format::project::load::load_project_from_reader(&bytes[..]).unwrap();
        let back =
            build_session_from_project(&reread, ENGINE_RATE, None, clip_builder(ENGINE_RATE));
        assert!(back.warnings.is_empty(), "{:?}", back.warnings);
        assert_eq!(back.session.banks.len(), 1);
        let cue = back.session.get_bank(0).unwrap().get_cue(0).unwrap();
        assert_eq!(cue.layers[0].elements.len(), 5);
    }

    #[test]
    fn playhead_ranges_are_rescaled_with_the_project() {
        let wav = temp_wav("ranges.wav", 44_100, 441);
        let mut project = sample_project(&wav, 441);
        project.session.sample_rate = 44_100;
        project.session.banks[0].cues[0].layers[0].elements[4].behavior =
            ElementPlaybackMode::Conditional(ConditionalSpec {
                strategy: ConditionStrategy::FirstMatch,
                default_clip: None,
                rules: vec![ConditionRule {
                    predicate: ConditionPredicate::PlayheadRange {
                        start: 44_100,
                        end: 88_200,
                    },
                    target_clip: 0,
                    weight: None,
                    priority: None,
                }],
                switch: Default::default(),
            });
        let loaded =
            build_session_from_project(&project, ENGINE_RATE, None, clip_builder(ENGINE_RATE));
        let cue = loaded.session.get_bank(0).unwrap().get_cue(0).unwrap();
        let params = cue.layers[0].elements[4].behavior_params.as_ref().unwrap();
        let predicate = &params["rules"][0]["predicate"];
        assert_eq!(
            (predicate["start"].as_u64(), predicate["end"].as_u64()),
            (Some(48_000), Some(96_000))
        );
    }

    #[test]
    fn missing_audio_is_reported_not_fatal() {
        let project = sample_project("/definitely/missing.wav", 100);
        let loaded =
            build_session_from_project(&project, ENGINE_RATE, None, clip_builder(ENGINE_RATE));
        assert_eq!(loaded.warnings.len(), 5);
        let cue = loaded.session.get_bank(0).unwrap().get_cue(0).unwrap();
        assert_eq!(
            cue.layers[0].elements.len(),
            5,
            "elements survive even if their audio is missing"
        );
        // So do their clips, as silent placeholders that save back unchanged.
        let originals: Vec<_> = project.session.banks[0].cues[0].layers[0]
            .elements
            .iter()
            .flat_map(|e| e.clips.iter())
            .map(|c| {
                (
                    c.asset_path.clone(),
                    c.element_offset_samples,
                    c.length_samples,
                )
            })
            .collect();
        let kept: Vec<_> = cue.layers[0]
            .elements
            .iter()
            .flat_map(|e| e.clips.iter())
            .map(|c| {
                (
                    c.asset_id.clone(),
                    c.element_offset_samples,
                    c.len_samples(),
                )
            })
            .collect();
        assert!(!kept.is_empty());
        assert!(
            cue.layers[0]
                .elements
                .iter()
                .flat_map(|e| e.clips.iter())
                .all(|c| c.data.is_none())
        );
        assert_eq!(kept, originals, "same rate here, so the same positions");
    }

    #[test]
    fn ids_are_unique_within_a_cue() {
        let wav = temp_wav("ids.wav", ENGINE_RATE, 100);
        let mut project = sample_project(&wav, 100);
        let layer = project.session.banks[0].cues[0].layers[0].clone();
        project.session.banks[0].cues[0].layers.push(layer);
        let loaded =
            build_session_from_project(&project, ENGINE_RATE, None, clip_builder(ENGINE_RATE));
        let cue = loaded.session.get_bank(0).unwrap().get_cue(0).unwrap();
        let mut element_ids: Vec<u64> = cue
            .layers
            .iter()
            .flat_map(|l| l.elements.iter().map(|e| e.id))
            .collect();
        let mut clip_ids: Vec<u64> = cue
            .layers
            .iter()
            .flat_map(|l| l.elements.iter().flat_map(|e| e.clips.iter().map(|c| c.id)))
            .collect();
        let (n_el, n_clip) = (element_ids.len(), clip_ids.len());
        element_ids.dedup();
        clip_ids.sort();
        clip_ids.dedup();
        element_ids.sort();
        element_ids.dedup();
        assert_eq!((element_ids.len(), clip_ids.len()), (n_el, n_clip));
        assert_ne!(cue.layers[0].id, cue.layers[1].id);
    }

    #[test]
    fn bank_export_keeps_curve_effect_and_jump_params_and_drops_foreign_states_and_labels() {
        let mut state = DawState::new(ENGINE_RATE);
        let (mut engine, _audio) = opentone_runtime::create_engine(ENGINE_RATE, 2);
        engine.send(opentone_runtime::EngineMessage::AddLayerToCue {
            bank_id: 0,
            cue_id: 0,
        });
        // Bank 0 reads `vol_p` (volume curve), `fx_p` (effect follow), `jump_p` (jump condition).
        engine.send(opentone_runtime::EngineMessage::SetLayerVolumeCurve {
            bank_id: 0,
            cue_id: 0,
            layer_id: 0,
            curve: Some(opentone_runtime::VolumeCurve::new(
                "vol_p",
                [(0.0, -20.0), (1.0, 0.0)],
            )),
        });
        let mut lp = opentone_runtime::Effect::new(opentone_runtime::EffectKind::LowPass {
            cutoff_hz: 1000.0,
            q: 0.707,
        });
        lp.follow.push(opentone_runtime::Follow {
            setting: "cutoff_hz".into(),
            parameter: "fx_p".into(),
            points: vec![(0.0, 200.0), (1.0, 8000.0)],
        });
        engine.send(opentone_runtime::EngineMessage::SetLayerEffects {
            bank_id: 0,
            cue_id: 0,
            layer_id: 0,
            effects: vec![lp],
        });
        engine.send(opentone_runtime::EngineMessage::AddJump {
            bank_id: 0,
            cue_id: 0,
            start: 0,
            end: 48_000,
        });
        engine.send(opentone_runtime::EngineMessage::SetJump {
            bank_id: 0,
            cue_id: 0,
            jump: opentone_runtime::Jump {
                id: 0,
                start: 0,
                end: 48_000,
                condition: Some(opentone_runtime::ParamCondition {
                    key: "jump_p".into(),
                    op: opentone_runtime::CmpOp::Gt,
                    value: 0.5,
                }),
                at: opentone_runtime::JumpAt::End,
                to: opentone_runtime::JumpTo::Start,
            },
        });
        for name in ["vol_p", "fx_p", "jump_p", "unrelated_p"] {
            engine.send(opentone_runtime::EngineMessage::DefineParameter {
                name: name.into(),
                definition: Some(opentone_runtime::ParameterDef::new(0.5, 0.0, 1.0)),
            });
            engine.send(opentone_runtime::EngineMessage::SetParameterLabels {
                name: name.into(),
                labels: vec![("low".into(), 0.0)],
            });
        }
        engine.send(opentone_runtime::EngineMessage::AddStateGroup {
            name: "ForeignStates".into(),
        });
        for event in engine.poll_events() {
            if let opentone_runtime::UIEvent::SessionUpdated(info) = event {
                state.update_session(info);
            }
        }

        let exported = build_bank_project(&state, 0).expect("bank export");
        let mut param_names: Vec<&str> = exported
            .session
            .parameters
            .iter()
            .map(|p| p.name.as_str())
            .collect();
        param_names.sort_unstable();
        assert_eq!(param_names, ["fx_p", "jump_p", "vol_p"]);

        let mut label_names: Vec<&str> = exported
            .session
            .parameter_labels
            .iter()
            .map(|l| l.name.as_str())
            .collect();
        label_names.sort_unstable();
        assert_eq!(label_names, ["fx_p", "jump_p", "vol_p"]);
        assert!(
            exported.session.state_groups.is_empty(),
            "unrelated state groups are not leaked into .rgxbank"
        );
    }

    /// The project's paths: its asset list's, then its clips'.
    fn paths(project: &Project) -> Vec<String> {
        let clips = project
            .session
            .banks
            .iter()
            .flat_map(|b| &b.cues)
            .flat_map(|c| &c.layers)
            .flat_map(|l| &l.elements)
            .flat_map(|e| &e.clips)
            .map(|c| c.asset_path.clone());
        project
            .assets
            .iter()
            .map(|a| a.path.clone())
            .chain(clips)
            .collect()
    }

    #[test]
    fn paths_inside_a_root_given_relative_to_here_are_stored_relative() {
        let here = std::env::current_dir().unwrap();
        let wav = here.join("music").join("a.wav");
        let mut project = sample_project(wav.to_str().unwrap(), 100);
        // The folder of "song.otp" is "": here.
        rebase_project_paths_relative(&mut project, std::path::Path::new(""));
        assert!(
            paths(&project).iter().all(|p| p == "music/a.wav"),
            "{:?}",
            paths(&project)
        );
        let mut project = sample_project(wav.to_str().unwrap(), 100);
        rebase_project_paths_relative(&mut project, std::path::Path::new("music"));
        assert!(
            paths(&project).iter().all(|p| p == "a.wav"),
            "{:?}",
            paths(&project)
        );
    }

    #[test]
    fn an_empty_path_is_not_resolved_to_the_root() {
        let mut project = sample_project("/music/a.wav", 100);
        for asset in &mut project.assets {
            asset.path.clear();
        }
        for bank in &mut project.session.banks {
            for clip in bank
                .cues
                .iter_mut()
                .flat_map(|c| &mut c.layers)
                .flat_map(|l| &mut l.elements)
                .flat_map(|e| &mut e.clips)
            {
                clip.asset_path.clear();
            }
        }
        resolve_project_paths(&mut project, std::path::Path::new("/music"));
        assert!(
            paths(&project).iter().all(String::is_empty),
            "{:?}",
            paths(&project)
        );
    }

    #[test]
    fn a_bank_added_to_the_editor_s_list_is_written_as_its_own_bank_file() {
        let wav = temp_wav("updatebank.wav", ENGINE_RATE, 480);
        let project = sample_project(&wav, 480);
        let loaded =
            build_session_from_project(&project, ENGINE_RATE, None, clip_builder(ENGINE_RATE));
        let mut state = state_from_session(&loaded.session, loaded.active_cue);
        let mut extra = state.banks[1].clone();
        extra.id = 5;
        extra.name = "Extra".into();
        state.update_bank(extra);
        let file = build_bank_project(&state, 5).unwrap();
        assert_eq!(file.session.banks[0].name, "Extra");
        assert_eq!(
            build_bank_project(&state, 0).unwrap().session.banks[0].name,
            "Music"
        );
    }
}
