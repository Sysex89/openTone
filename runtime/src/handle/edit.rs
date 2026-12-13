//! Edits of the session: what each [`EngineMessage`] that changes the session does to it.
//!
//! [`AudioEngineHandle::apply_edit`] only routes a message to its edit. Edits of one cue are
//! functions of that cue; edits that reach further (other banks, loads, undo history, the
//! transport) are methods of the handle.

use std::collections::{BTreeSet, HashMap};

use super::{
    AudioEngineHandle, Command, EngineMessage, MAX_CLIP_GAIN_DB, PastedElement, PendingLoad,
    UIEvent, cue_mut, default_session, find_element_mut, move_target,
};
use crate::cue::{CueRule, Jump, Marker, TempoMarker};
use crate::element::{Clip, Element, ElementType};
use crate::layer::{Effect, EffectKind, Layer};
use crate::{Bank, BankId, Cue, CueId, MAIN_VOICE, ParameterDef, Session, StateGroup, unique_name};

/// Tempo used in place of one that is not a positive number.
const FALLBACK_BPM: f64 = 120.0;

impl AudioEngineHandle {
    /// Apply an edit to the session. Returns true if playback must restart from the top
    /// (a different session or cue).
    pub(super) fn apply_edit(&mut self, message: EngineMessage) -> bool {
        use EngineMessage as M;
        match message {
            // Tracks.
            M::AddLayerToCue { bank_id, cue_id } => self.edit_cue(bank_id, cue_id, add_layer),
            M::RenameLayer {
                bank_id,
                cue_id,
                layer_id,
                new_name,
            } => self.edit_layer(bank_id, cue_id, layer_id, |l| l.name = new_name),
            M::DeleteLayer {
                bank_id,
                cue_id,
                layer_id,
            } => self.edit_cue(bank_id, cue_id, |c| c.layers.retain(|l| l.id != layer_id)),
            M::MoveLayer {
                bank_id,
                cue_id,
                layer_id,
                new_index,
            } => self.edit_cue(bank_id, cue_id, |c| move_layer(c, layer_id, new_index)),
            M::SetLayerMix {
                bank_id,
                cue_id,
                layer_id,
                volume,
                pan,
                mute,
                solo,
            } => self.edit_layer(bank_id, cue_id, layer_id, |l| {
                // Not a (finite) number: leave the setting as it was.
                l.volume = crate::layer::volume_or(volume, l.volume);
                if !pan.is_nan() {
                    l.pan = pan.clamp(-1.0, 1.0);
                }
                l.mute = mute;
                l.solo = solo;
            }),
            M::SetLayerEffects {
                bank_id,
                cue_id,
                layer_id,
                effects,
            } => self.edit_layer(bank_id, cue_id, layer_id, |l| {
                l.effects = effects.into_iter().map(finite_effect).collect();
            }),
            M::SetLayerVolumeCurve {
                bank_id,
                cue_id,
                layer_id,
                curve,
            } => self.edit_layer(bank_id, cue_id, layer_id, |l| l.volume_curve = curve),

            // Markers, tempo and jumps.
            M::AddMarker {
                bank_id,
                cue_id,
                name,
                position,
            } => self.edit_cue(bank_id, cue_id, |c| {
                let id = c.next_marker_id();
                c.markers.push(Marker { id, name, position });
            }),
            M::SetMarker {
                bank_id,
                cue_id,
                marker_id,
                name,
                position,
            } => self.edit_cue(bank_id, cue_id, |c| {
                if let Some(marker) = c.markers.iter_mut().find(|m| m.id == marker_id) {
                    marker.name = name;
                    marker.position = position;
                }
            }),
            M::DeleteMarker {
                bank_id,
                cue_id,
                marker_id,
            } => self.edit_cue(bank_id, cue_id, |c| c.markers.retain(|m| m.id != marker_id)),
            M::AddTempoMarker {
                bank_id,
                cue_id,
                position,
                bpm,
                beats_per_bar,
                beat_unit,
            } => self.edit_cue(bank_id, cue_id, |c| {
                let id = c.next_tempo_id();
                c.tempo.push(TempoMarker {
                    id,
                    position,
                    bpm: valid_bpm(bpm).unwrap_or(FALLBACK_BPM),
                    beats_per_bar: beats_per_bar.max(1),
                    beat_unit: beat_unit.max(1),
                });
            }),
            M::SetTempoMarker {
                bank_id,
                cue_id,
                tempo,
            } => self.edit_cue(bank_id, cue_id, |c| set_tempo_marker(c, tempo)),
            M::DeleteTempoMarker {
                bank_id,
                cue_id,
                tempo_id,
            } => self.edit_cue(bank_id, cue_id, |c| c.tempo.retain(|t| t.id != tempo_id)),
            M::AddJump {
                bank_id,
                cue_id,
                start,
                end,
            } => self.edit_cue(bank_id, cue_id, |c| {
                let id = c.next_jump_id();
                c.jumps.push(Jump::new(id, start, end));
            }),
            M::SetJump {
                bank_id,
                cue_id,
                jump,
            } => self.edit_cue(bank_id, cue_id, |c| set_jump(c, jump)),
            M::DeleteJump {
                bank_id,
                cue_id,
                jump_id,
            } => self.edit_cue(bank_id, cue_id, |c| c.jumps.retain(|j| j.id != jump_id)),

            // Changes of cue.
            M::SetCueLeave {
                bank_id,
                cue_id,
                leave,
            } => self.edit_cue(bank_id, cue_id, |c| c.leave = leave),
            M::SetCueEnter {
                bank_id,
                cue_id,
                enter,
            } => self.edit_cue(bank_id, cue_id, |c| c.enter = enter),
            M::SetCueStinger {
                bank_id,
                cue_id,
                stinger,
            } => self.edit_cue(bank_id, cue_id, |c| c.stinger = stinger),
            M::SetCueSfx {
                bank_id,
                cue_id,
                sfx,
            } => self.edit_cue(bank_id, cue_id, |c| c.sfx = sfx),
            M::SetCueBus {
                bank_id,
                cue_id,
                bus,
            } => self.edit_cue(bank_id, cue_id, |c| {
                c.bus = if bus.is_empty() {
                    crate::DEFAULT_MUSIC_BUS.to_string()
                } else {
                    bus
                };
            }),
            M::AddCueRule {
                bank_id,
                cue_id,
                to,
            } => self.edit_cue(bank_id, cue_id, |c| {
                c.rules.push(CueRule {
                    to,
                    leave: None,
                    enter: None,
                    bridge: None,
                });
            }),
            M::SetCueRule {
                bank_id,
                cue_id,
                index,
                rule,
            } => self.edit_cue(bank_id, cue_id, |c| {
                if let Some(slot) = c.rules.get_mut(index) {
                    *slot = rule;
                }
            }),
            M::DeleteCueRule {
                bank_id,
                cue_id,
                index,
            } => self.edit_cue(bank_id, cue_id, |c| {
                if index < c.rules.len() {
                    c.rules.remove(index);
                }
            }),

            // Elements.
            M::AddElementToCue {
                bank_id,
                cue_id,
                layer_id,
                element_type,
                name,
                start_time_samples,
                duration_samples,
            } => self.edit_cue(bank_id, cue_id, |c| {
                let place = (start_time_samples, duration_samples);
                add_element(c, layer_id, element_type, name, place);
            }),
            M::MoveElementInCue {
                bank_id,
                cue_id,
                element_id,
                new_layer_id,
                new_start_time_samples,
                new_duration_samples,
            } => self.edit_cue(bank_id, cue_id, |c| {
                let place = (new_start_time_samples, new_duration_samples);
                move_element(c, element_id, new_layer_id, place);
            }),
            M::SetElementTypeInCue {
                bank_id,
                cue_id,
                element_id,
                element_type,
            } => self.edit_element(bank_id, cue_id, element_id, |e| {
                e.element_type = element_type;
            }),
            M::RenameElementInCue {
                bank_id,
                cue_id,
                element_id,
                new_name,
            } => self.edit_element(bank_id, cue_id, element_id, |e| e.name = new_name),
            M::SetElementBehaviorParams {
                bank_id,
                cue_id,
                element_id,
                params,
            } => self.edit_element(bank_id, cue_id, element_id, |e| {
                e.set_behavior_params(params);
            }),
            M::DeleteElementInCue {
                bank_id,
                cue_id,
                element_id,
            } => self.edit_cue(bank_id, cue_id, |c| {
                for layer in &mut c.layers {
                    layer.elements.retain(|e| e.id != element_id);
                }
            }),
            M::UnlinkElement {
                bank_id,
                cue_id,
                element_id,
            } => {
                self.edit_element(bank_id, cue_id, element_id, |e| e.link = None);
                self.tidy_links();
            }
            M::DuplicateElementInCue {
                bank_id,
                cue_id,
                element_id,
                offset_samples,
                linked,
            } => self.duplicate_element(bank_id, cue_id, element_id, offset_samples, linked),
            M::PasteElements {
                bank_id,
                cue_id,
                elements,
            } => self.paste_elements(bank_id, cue_id, elements),

            // Clips.
            M::SetClipGain { clip_id, gain_db } => self.edit_clip(clip_id, |c| {
                c.set_gain_db(if gain_db.is_nan() {
                    0.0
                } else {
                    gain_db.min(MAX_CLIP_GAIN_DB)
                });
            }),
            M::SetClipTrim {
                clip_id,
                element_offset_samples,
                source_offset_samples,
                length_samples,
            } => self.edit_clip(clip_id, |c| {
                c.element_offset_samples = element_offset_samples;
                c.set_trim(source_offset_samples, length_samples);
            }),
            M::SetClipFades {
                clip_id,
                fade_in_samples,
                fade_out_samples,
                curve,
            } => self.edit_clip(clip_id, |c| {
                c.set_fades(fade_in_samples, fade_out_samples);
                c.fade_curve = curve;
            }),
            M::AddClip {
                bank_id,
                cue_id,
                element_id,
                mut clip,
            } => {
                self.add_clip(bank_id, cue_id, element_id, &mut clip);
            }
            M::MoveClip {
                clip_id,
                new_element_offset_samples,
                new_element_id,
            } => {
                if let Some(cue) = self.active_cue_mut() {
                    move_clip(cue, clip_id, new_element_id, new_element_offset_samples);
                }
            }
            M::DeleteClip(clip_id) => {
                if let Some(cue) = self.active_cue_mut() {
                    for element in cue.layers.iter_mut().flat_map(|l| l.elements.iter_mut()) {
                        element.remove_clip(clip_id);
                    }
                }
            }
            M::RelinkAudio { from, to } => self.relink_audio(&from, &to),

            // Banks and cues.
            M::CreateBank {
                name,
                load_priority,
            } => {
                let name = self.free_bank_name(&name, None);
                let id = self.session.allocate_bank_id();
                self.session.add_bank(Bank::new(id, name, load_priority));
                // An empty bank has nothing to load.
                let _ = self.session.load_bank(id);
            }
            M::AddBank(bank) => self.add_banks(vec![*bank]),
            M::AddBanks(banks) => self.add_banks(banks),
            M::LoadBank(bank_id) => self.load_bank(bank_id),
            M::UnloadBank(bank_id) => self.unload_bank(bank_id),
            M::DeleteBank(bank_id) => return self.delete_bank(bank_id),
            M::SetBankLoadPriority {
                bank_id,
                load_priority,
            } => self.edit_bank(bank_id, |b| b.load_priority = load_priority),
            M::RenameBank { bank_id, new_name } => {
                let new_name = self.free_bank_name(&new_name, Some(bank_id));
                self.edit_bank(bank_id, |b| b.name = new_name)
            }
            M::CreateCue { bank_id, name } => {
                let sample_rate = self.sample_rate;
                self.edit_bank(bank_id, |b| {
                    let id = b.allocate_cue_id();
                    let name = free_cue_name(b, &name, None);
                    b.add_cue(Cue::new(id, name, sample_rate));
                });
            }
            M::SelectCue { bank_id, cue_id } => return self.select_cue(bank_id, cue_id),
            M::ClearActiveCue => return self.clear_active_cue(),
            M::RenameCue {
                bank_id,
                cue_id,
                new_name,
            } => self.edit_bank(bank_id, |b| {
                let new_name = free_cue_name(b, &new_name, Some(cue_id));
                if let Some(cue) = b.get_cue_mut(cue_id) {
                    cue.name = new_name;
                }
            }),
            M::DuplicateCue { bank_id, cue_id } => self.edit_bank(bank_id, |b| {
                if let Some(copy) = b.get_cue(cue_id).cloned() {
                    let id = b.allocate_cue_id();
                    let mut copy = duplicate_cue(copy, id);
                    copy.name = free_cue_name(b, &copy.name, None);
                    b.add_cue(copy);
                }
            }),
            M::DeleteCue { bank_id, cue_id } => return self.delete_cue(bank_id, cue_id),

            // Session settings.
            M::DefineParameter { name, definition } => {
                let before = self.defaults_read();
                self.define_parameter(&name, definition);
                self.follow_defaults(before);
            }
            M::SetParameterLabels { name, labels } => {
                if labels.is_empty() {
                    self.session.parameter_labels.remove(&name);
                } else {
                    self.session.parameter_labels.insert(name, labels);
                }
            }
            M::SetMasterVolume { volume } => {
                let settings = &mut self.session.global_settings;
                settings.master_volume = crate::layer::volume_or(volume, settings.master_volume);
            }
            M::SetFadeTime { ms } => self.session.global_settings.fade_ms = ms,
            M::SetDucking { mut duck } => {
                duck.depth_db = if duck.depth_db.is_nan() {
                    0.0
                } else {
                    duck.depth_db.min(0.0)
                };
                self.session.global_settings.duck = duck;
            }
            M::AddBus { name } => {
                if self.session.buses.len() < crate::MAX_BUSES {
                    let wanted = if name.trim().is_empty() {
                        "Bus"
                    } else {
                        name.trim()
                    };
                    let name =
                        unique_name(wanted, |n| self.session.buses.iter().any(|b| b.name == n));
                    let id = self.session.allocate_bus_id();
                    self.session.buses.push(crate::Bus::new(id, name, true));
                    self.sync_buses(false);
                }
            }
            M::DeleteBus { bus_id } => {
                if self.session.buses.len() > 1
                    && let Some(pos) = self.session.buses.iter().position(|b| b.id == bus_id)
                {
                    let removed = self.session.buses.remove(pos);
                    let fallback = self.session.buses[0].name.clone();
                    for bank in self.session.banks.values_mut() {
                        for cue in bank.cues.values_mut() {
                            if cue.bus == removed.name {
                                cue.bus = fallback.clone();
                            }
                        }
                    }
                    self.sync_buses(false);
                }
            }
            M::RenameBus { bus_id, name } => {
                let trimmed = name.trim();
                if !trimmed.is_empty()
                    && let Some(old_name) = self.session.get_bus(bus_id).map(|b| b.name.clone())
                {
                    let new_name = unique_name(trimmed, |n| {
                        self.session
                            .buses
                            .iter()
                            .any(|b| b.id != bus_id && b.name == n)
                    });
                    if let Some(bus) = self.session.get_bus_mut(bus_id) {
                        bus.name = new_name.clone();
                    }
                    if old_name != new_name {
                        for bank in self.session.banks.values_mut() {
                            for cue in bank.cues.values_mut() {
                                if cue.bus == old_name {
                                    cue.bus = new_name.clone();
                                }
                            }
                        }
                    }
                    self.sync_buses(false);
                }
            }
            M::SetBusVolume { bus_id, volume } => {
                if let Some(bus) = self.session.get_bus_mut(bus_id) {
                    bus.volume = crate::layer::volume_or(volume, bus.volume);
                    self.sync_buses(false);
                }
            }
            M::SetBusMute { bus_id, mute } => {
                if let Some(bus) = self.session.get_bus_mut(bus_id) {
                    bus.mute = mute;
                    self.sync_buses(false);
                }
            }
            M::SetBusDucks { bus_id, ducks } => {
                if let Some(bus) = self.session.get_bus_mut(bus_id) {
                    bus.ducks = ducks;
                    self.sync_buses(false);
                }
            }
            M::AddStateGroup { name } => {
                let groups = &self.session.state_groups;
                let name = unique_name(&name, |n| groups.iter().any(|g| g.name == n));
                self.session.state_groups.push(StateGroup::new(name));
            }
            M::SetStateGroup { index, mut group } => {
                distinct_names(&mut group, &self.session.state_groups, index);
                if let Some(slot) = self.session.state_groups.get_mut(index) {
                    if let Some(now) = self.states_now.remove(&slot.name)
                        && let Some(state) = state_after_edit(slot, &group, &now)
                    {
                        self.states_now.insert(group.name.clone(), state);
                    }
                    *slot = group;
                }
            }
            M::DeleteStateGroup { index } => {
                if index < self.session.state_groups.len() {
                    let group = self.session.state_groups.remove(index);
                    self.states_now.remove(&group.name);
                }
            }

            // Whole sessions.
            M::SaveProject { path } => {
                self.session.project_path = Some(path);
                self.saved_version = self.version;
            }
            M::ReplaceSession {
                session,
                active_cue,
            } => return self.install_session(*session, active_cue),
            M::NewProject { name, sample_rate } => {
                let rate = sample_rate.unwrap_or(self.sample_rate);
                let session = default_session(name, rate);
                return self.install_session(session, Some((0, 0)));
            }

            // Not edits: the transport, the game's side and undo are handled elsewhere.
            M::Play
            | M::Pause
            | M::Stop
            | M::Seek(_)
            | M::NextPass
            | M::SetLoopEnabled { .. }
            | M::SetLoopRange { .. }
            | M::SetParameter { .. }
            | M::ResetParameter { .. }
            | M::TransitionTo { .. }
            | M::PlayAlongside { .. }
            | M::PlayStinger { .. }
            | M::StopVoice { .. }
            | M::StopVoiceImmediate { .. }
            | M::ClearResumePosition { .. }
            | M::SetState { .. }
            | M::SetParameterLabel { .. }
            | M::Duck(_)
            | M::Undo
            | M::Redo => {}
        }
        false
    }

    /// Apply `edit` to a cue, if there is one at `bank_id`, `cue_id`.
    fn edit_cue(&mut self, bank_id: BankId, cue_id: CueId, edit: impl FnOnce(&mut Cue)) {
        if let Some(cue) = cue_mut(&mut self.session, bank_id, cue_id) {
            edit(cue);
        }
    }

    /// Apply `edit` to a layer of a cue, if there is one.
    fn edit_layer(
        &mut self,
        bank_id: BankId,
        cue_id: CueId,
        layer_id: u64,
        edit: impl FnOnce(&mut Layer),
    ) {
        self.edit_cue(bank_id, cue_id, |c| {
            if let Some(layer) = c.get_layer_mut(layer_id) {
                edit(layer);
            }
        });
    }

    /// Apply `edit` to an element of a cue, if there is one.
    fn edit_element(
        &mut self,
        bank_id: BankId,
        cue_id: CueId,
        element_id: u64,
        edit: impl FnOnce(&mut Element),
    ) {
        self.edit_cue(bank_id, cue_id, |c| {
            if let Some(element) = find_element_mut(c, element_id) {
                edit(element);
            }
        });
    }

    /// Apply `edit` to a clip of the active cue, if there is one.
    fn edit_clip(&mut self, clip_id: u64, edit: impl FnOnce(&mut Clip)) {
        if let Some(clip) = self.active_clip_mut(clip_id) {
            edit(clip);
        }
    }

    /// Apply `edit` to a bank, if there is one.
    fn edit_bank(&mut self, bank_id: BankId, edit: impl FnOnce(&mut Bank)) {
        if let Some(bank) = self.session.get_bank_mut(bank_id) {
            edit(bank);
        }
    }

    /// A copy of an element after it on its track (or `offset_samples` after its start),
    /// sharing its link if `linked`.
    fn duplicate_element(
        &mut self,
        bank_id: BankId,
        cue_id: CueId,
        element_id: u64,
        offset_samples: Option<u64>,
        linked: bool,
    ) {
        // Before the cue is borrowed: an original with no link is given one here.
        let link = if linked {
            self.link_of((bank_id, cue_id, element_id))
        } else {
            None
        };
        let Some(cue) = cue_mut(&mut self.session, bank_id, cue_id) else {
            return;
        };
        let Some(original) = cue
            .layers
            .iter()
            .flat_map(|l| l.elements.iter())
            .find(|e| e.id == element_id)
            .cloned()
        else {
            return;
        };
        let id = cue.next_element_id();
        let mut copy =
            original.duplicate(id, format!("{} Copy", original.name), || cue.next_clip_id());
        copy.start_time_samples = original
            .start_time_samples
            .saturating_add(offset_samples.unwrap_or(original.duration_samples));
        copy.link = link;
        if copy.link.is_some() {
            copy.name = original.name.clone();
        }
        if let Some(layer) = cue.get_layer_mut(original.layer_id) {
            layer.elements.push(copy);
        }
    }

    /// Paste elements into a cue, adding tracks for them if it has too few.
    fn paste_elements(&mut self, bank_id: BankId, cue_id: CueId, elements: Vec<PastedElement>) {
        // Linked pastes share their originals' link (given one if they have none).
        let links: Vec<Option<u64>> = elements
            .iter()
            .map(|p| p.link_to.and_then(|key| self.link_of(key)))
            .collect();
        let sources: Vec<(BankId, CueId, u64)> =
            elements.iter().filter_map(|p| p.link_to).collect();
        let bank_loaded = self.session.get_bank(bank_id).is_some_and(|b| b.is_loaded);
        let loader = self.loads.loader().clone();
        let mut needs_audio = false;
        if let Some(cue) = cue_mut(&mut self.session, bank_id, cue_id) {
            let tracks = elements.iter().map(|e| e.track + 1).max().unwrap_or(0);
            while cue.layers.len() < tracks {
                add_layer(cue);
            }
            for (pasted, link) in elements.into_iter().zip(links) {
                let id = cue.next_element_id();
                let source = &pasted.element;
                let mut copy = source.duplicate(id, source.name.clone(), || cue.next_clip_id());
                for clip in &mut copy.clips {
                    if !bank_loaded {
                        clip.data = None;
                    } else if clip.data.is_none() {
                        clip.data = loader.loaded(&clip.asset_id);
                        if clip.data.is_none() {
                            needs_audio = true;
                        }
                    }
                }
                let layer = &mut cue.layers[pasted.track];
                copy.layer_id = layer.id;
                copy.start_time_samples = pasted.start_time_samples;
                copy.link = link;
                layer.elements.push(copy);
            }
        }
        // The links take their originals' contents as they are now.
        for source in sources {
            self.sync_links(source);
        }
        if needs_audio {
            self.request_bank_audio(bank_id);
        }
    }

    /// Point every clip that plays the file `from` at the file `to`, and load it.
    fn relink_audio(&mut self, from: &str, to: &str) {
        let name = std::path::Path::new(to)
            .file_name()
            .map_or_else(|| to.to_string(), |n| n.to_string_lossy().into_owned());
        for bank in self.session.banks.values_mut() {
            bank.relink_audio(from, to, &name);
        }
        self.missing_files.remove(from);
        let loaded: Vec<BankId> = self.session.loaded_banks().to_vec();
        for bank_id in loaded {
            self.request_bank_audio(bank_id);
        }
    }

    /// `wanted`, numbered if another bank (not `except`) has it (see [`unique_name`]).
    fn free_bank_name(&self, wanted: &str, except: Option<BankId>) -> String {
        let banks = &self.session.banks;
        unique_name(wanted, |name| {
            banks
                .values()
                .any(|b| Some(b.id) != except && b.name == name)
        })
    }

    /// Add banks under new IDs, as one import (each its own, even where some shared one, as
    /// banks of different projects may). Rules and bridges from one of them to a cue of
    /// another (or of itself) are kept, pointed at the new IDs; those to a bank not among
    /// them, which belonged to another session, are dropped. Elements linked within the
    /// import stay linked, under new link IDs, so none joins an element already here.
    fn add_banks(&mut self, mut banks: Vec<Bank>) {
        // Each its own new ID, even where they shared one (coming from different projects).
        let new_ids: Vec<BankId> = banks
            .iter()
            .map(|_| self.session.allocate_bank_id())
            .collect();
        // An old ID to a new one: the first bank that had it (for a rule to another bank).
        let mut ids: HashMap<BankId, BankId> = HashMap::new();
        for (bank, &new) in banks.iter().zip(&new_ids) {
            ids.entry(bank.id).or_insert(new);
        }
        let mut links: HashMap<u64, u64> = HashMap::new();
        for (bank, &new) in banks.iter_mut().zip(&new_ids) {
            // A rule to the bank's own old ID is to the bank itself.
            let own = bank.id;
            let renumber = |id: BankId| {
                if id == own {
                    Some(new)
                } else {
                    ids.get(&id).copied()
                }
            };
            for cue in bank.cues.values_mut() {
                cue.rules.retain_mut(|rule| {
                    let Some(to) = renumber(rule.to.0) else {
                        return false;
                    };
                    rule.to.0 = to;
                    rule.bridge = rule
                        .bridge
                        .and_then(|(bank, cue)| renumber(bank).map(|bank| (bank, cue)));
                    true
                });
            }
            bank.id = new;
            let elements = bank
                .cues
                .values_mut()
                .flat_map(|c| c.layers.iter_mut())
                .flat_map(|l| l.elements.iter_mut());
            for element in elements {
                if let Some(link) = &mut element.link {
                    *link = *links.entry(*link).or_insert_with(|| {
                        self.session.next_link_id += 1;
                        self.session.next_link_id - 1
                    });
                }
            }
        }
        for mut bank in banks {
            bank.name = self.free_bank_name(&bank.name, None);
            let (id, loaded) = (bank.id, bank.is_loaded);
            self.session.add_bank(bank);
            // Audio it lacks (missing where it came from) is looked for, and reported
            // missing if it is not found.
            if loaded {
                self.request_bank_audio(id);
            }
        }
    }

    /// Unload a bank's audio, unless the active cue is in it.
    fn unload_bank(&mut self, bank_id: BankId) {
        let active = matches!(self.active_cue, Some((b, _)) if b == bank_id);
        if active || self.session.unload_bank(bank_id).is_err() {
            return;
        }
        // Undo history must not keep the audio alive either.
        for snapshot in self.undo.iter_mut().chain(self.redo.iter_mut()) {
            if let Some(bank) = snapshot.session.get_bank_mut(bank_id) {
                bank.release_audio();
            }
        }
        self.forget_bank_loads(bank_id);
        self.ui_events.push_back(UIEvent::BankUnloaded(bank_id));
    }

    /// Remove a bank, and every rule and state that leads to one of its cues. Returns
    /// whether playback must restart (see [`Self::forget_cues`]).
    fn delete_bank(&mut self, bank_id: BankId) -> bool {
        if self.session.remove_bank(bank_id).is_err() {
            return false;
        }
        self.forget_bank_loads(bank_id);
        self.forget_cues(|(b, _)| b == bank_id)
    }

    /// Stop waiting for a bank's audio.
    fn forget_bank_loads(&mut self, bank_id: BankId) {
        self.pending_loads.retain(
            |_, load| !matches!(load, PendingLoad::BankAudio { bank_id: b } if *b == bank_id),
        );
    }

    /// Make a cue the active one, loading its bank if needed; not one that is not there.
    /// Returns whether it changed.
    fn select_cue(&mut self, bank_id: BankId, cue_id: CueId) -> bool {
        let exists = self
            .session
            .get_bank(bank_id)
            .is_some_and(|b| b.get_cue(cue_id).is_some());
        if !exists || self.active_cue == Some((bank_id, cue_id)) {
            return false;
        }
        self.active_cue = Some((bank_id, cue_id));
        self.is_playing = false;
        self.pending_cue = None;
        self.after_bridge.remove(&MAIN_VOICE);
        if self.session.get_bank(bank_id).is_some_and(|b| !b.is_loaded) {
            self.load_bank(bank_id);
        }
        true
    }

    /// Clear the active cue (for example, when selecting an empty bank). Returns whether it
    /// changed.
    fn clear_active_cue(&mut self) -> bool {
        if self.active_cue.is_none() {
            return false;
        }
        self.active_cue = None;
        self.is_playing = false;
        self.pending_cue = None;
        self.after_bridge.remove(&MAIN_VOICE);
        true
    }

    /// Remove a cue, and every rule and state that leads to it. Returns whether playback
    /// must restart (see [`Self::forget_cues`]).
    fn delete_cue(&mut self, bank_id: BankId, cue_id: CueId) -> bool {
        self.edit_bank(bank_id, |b| {
            b.remove_cue(cue_id);
        });
        self.forget_cues(|key| key == (bank_id, cue_id))
    }

    /// Define parameter `name` (`None`: take its definition away). A value set is kept in
    /// the new range.
    fn define_parameter(&mut self, name: &str, definition: Option<ParameterDef>) {
        match definition {
            Some(def) => {
                let def =
                    ParameterDef::new(def.default, def.min, def.max).with_speed(def.rise, def.fall);
                if let Some((id, Some(value))) = self.params.get_mut(name) {
                    let clamped = def.clamp(*value);
                    if clamped != *value {
                        *value = clamped;
                        let id = *id;
                        self.outbox.push_back(Command::SetParam {
                            id,
                            value: clamped,
                            immediate: true,
                        });
                    }
                }
                self.session.parameters.insert(name.to_string(), def);
            }
            None => {
                self.session.parameters.remove(name);
            }
        }
    }

    /// Cues for which `gone` holds were deleted: drop the rules that change to them, the
    /// bridges and states that lead to them, the active cue if it was one, and a change of
    /// cue under way to one. Returns true if the music, still on a cue that exists, was on
    /// its way to one that does not: playback must restart to call the change off.
    pub(super) fn forget_cues(&mut self, gone: impl Fn((BankId, CueId)) -> bool) -> bool {
        for cue in self
            .session
            .banks
            .values_mut()
            .flat_map(|b| b.cues.values_mut())
        {
            cue.rules.retain(|r| !gone(r.to));
            for rule in &mut cue.rules {
                if rule.bridge.is_some_and(&gone) {
                    rule.bridge = None;
                }
            }
        }
        let states = self
            .session
            .state_groups
            .iter_mut()
            .flat_map(|g| g.states.iter_mut());
        for state in states {
            if state.cue.is_some_and(&gone) {
                state.cue = None;
            }
        }
        // Voices besides the music on a deleted cue, or starting or changing to one, stop:
        // the audio thread would play it on, and the voices list it under a cue gone.
        // (A voice may be listed in both, playing one cue and changing to another.)
        let doomed: BTreeSet<crate::VoiceId> = self
            .voices
            .iter()
            .chain(self.voice_changes.iter())
            .filter(|&(_, &cue)| gone(cue))
            .map(|(&voice, _)| voice)
            .collect();
        let fade = self.frames(self.session.global_settings.fade_ms);
        for voice in doomed {
            self.voices.remove(&voice);
            self.voice_changes.remove(&voice);
            self.after_bridge.remove(&voice);
            self.beds.retain(|_, v| *v != voice);
            let curve = crate::element::CrossfadeCurve::Linear;
            self.outbox
                .push_back(Command::StopVoice { voice, fade, curve });
            self.ui_events.push_back(UIEvent::VoiceEnded { voice });
            self.ended_early.insert(voice);
        }
        let headed_for_gone = self.pending_cue.is_some_and(&gone)
            || self
                .after_bridge
                .get(&MAIN_VOICE)
                .is_some_and(|b| gone(b.bridge) || gone(b.then));
        self.after_bridge
            .retain(|_, b| !gone(b.bridge) && !gone(b.then));
        if headed_for_gone {
            self.pending_cue = None;
            self.after_bridge.remove(&MAIN_VOICE);
        }
        if self.active_cue.is_some_and(&gone) {
            self.active_cue = None;
            self.is_playing = false;
            self.pending_cue = None;
            self.after_bridge.remove(&MAIN_VOICE);
            return false; // No cue to play: the music is cleared.
        }
        if headed_for_gone && self.active_cue.is_some() {
            self.is_playing = false;
            return true;
        }
        false
    }

    /// Replace the whole session, unmodified, and restart. Returns true.
    fn install_session(&mut self, session: Session, active_cue: Option<(BankId, CueId)>) -> bool {
        self.session = session;
        self.active_cue = active_cue;
        self.unset_parameters();
        self.new_version();
        self.saved_version = self.version;
        self.sync_buses(true);
        self.restart()
    }
}

/// `effect` with settings that are not numbers put back to the kind's starting ones, and
/// follow points that are not numbers dropped.
fn finite_effect(mut effect: Effect) -> Effect {
    let start = EffectKind::all()
        .into_iter()
        .find(|k| k.same_kind(&effect.kind))
        .map_or([0.0; 4], |k| k.values());
    let values = effect.kind.values();
    let values = std::array::from_fn(|i| {
        if values[i].is_finite() {
            values[i]
        } else {
            start[i]
        }
    });
    effect.kind = effect.kind.with_values(values);
    for follow in &mut effect.follow {
        follow
            .points
            .retain(|(x, y)| x.is_finite() && y.is_finite());
    }
    effect
}

/// `bpm` if it is a usable tempo: a positive number.
fn valid_bpm(bpm: f64) -> Option<f64> {
    (bpm.is_finite() && bpm > 0.0).then_some(bpm)
}

/// A copy of `cue` under ID `id`. Its elements are its own: none stays linked to the
/// original's (as with a plain duplicate of an element).
/// `wanted`, numbered if another cue (not `except`) of `bank` has it.
fn free_cue_name(bank: &Bank, wanted: &str, except: Option<CueId>) -> String {
    unique_name(wanted, |name| {
        bank.cues
            .values()
            .any(|c| Some(c.id) != except && c.name == name)
    })
}

/// Give `group`, about to replace the group at `index` of `groups`, a name no other group
/// has, and its states names none of its others has (later ones numbered).
fn distinct_names(group: &mut StateGroup, groups: &[StateGroup], index: usize) {
    group.name = unique_name(&group.name, |name| {
        groups
            .iter()
            .enumerate()
            .any(|(i, g)| i != index && g.name == name)
    });
    for i in 0..group.states.len() {
        let (earlier, rest) = group.states.split_at_mut(i);
        rest[0].name = unique_name(&rest[0].name, |name| earlier.iter().any(|s| s.name == name));
    }
}

/// The state set on a group, `now`, once the group is edited from `before` to `after`:
/// the same state through a rename of the group, and through a rename of the state (found
/// by its place, where the group keeps its number of states); none if it was taken out.
fn state_after_edit(before: &StateGroup, after: &StateGroup, now: &str) -> Option<String> {
    if after.states.iter().any(|s| s.name == now) {
        return Some(now.to_string());
    }
    if before.states.len() != after.states.len() {
        return None;
    }
    let place = before.states.iter().position(|s| s.name == now)?;
    Some(after.states[place].name.clone())
}

fn duplicate_cue(mut cue: Cue, id: CueId) -> Cue {
    cue.id = id;
    cue.name = format!("{} Copy", cue.name);
    for element in cue.layers.iter_mut().flat_map(|l| l.elements.iter_mut()) {
        element.link = None;
    }
    cue
}

/// Add an empty layer at the bottom of a cue.
fn add_layer(cue: &mut Cue) {
    let id = cue.next_layer_id();
    let name = format!("Layer {}", cue.layers.len());
    cue.layers.push(Layer::new(id, name));
}

/// Move a layer to `new_index` (or the bottom, if past it).
fn move_layer(cue: &mut Cue, layer_id: u64, new_index: usize) {
    if let Some(index) = cue.layers.iter().position(|l| l.id == layer_id) {
        let layer = cue.layers.remove(index);
        let new_index = new_index.min(cue.layers.len());
        cue.layers.insert(new_index, layer);
    }
}

/// Replace the tempo marker with `tempo`'s ID by `tempo`, keeping its old tempo if the new
/// one is not usable.
fn set_tempo_marker(cue: &mut Cue, tempo: TempoMarker) {
    if let Some(slot) = cue.tempo.iter_mut().find(|t| t.id == tempo.id) {
        *slot = TempoMarker {
            bpm: valid_bpm(tempo.bpm).unwrap_or(slot.bpm),
            beats_per_bar: tempo.beats_per_bar.max(1),
            beat_unit: tempo.beat_unit.max(1),
            ..tempo
        };
    }
}

/// Replace the jump with `jump`'s ID by `jump`, its start and end in order.
fn set_jump(cue: &mut Cue, jump: Jump) {
    if let Some(slot) = cue.jumps.iter_mut().find(|j| j.id == jump.id) {
        let (start, end) = (jump.start.min(jump.end), jump.start.max(jump.end));
        *slot = Jump { start, end, ..jump };
    }
}

/// Add an element to a layer, at `(start, duration)` in samples.
fn add_element(
    cue: &mut Cue,
    layer_id: u64,
    element_type: ElementType,
    name: String,
    (start, duration): (u64, u64),
) {
    // No ID is used up for a layer that is not there.
    if cue.get_layer(layer_id).is_none() {
        return;
    }
    let id = cue.next_element_id();
    if let Some(layer) = cue.get_layer_mut(layer_id) {
        let element = Element::new(id, layer_id, element_type, name, start, duration);
        layer.elements.push(element);
    }
}

/// Move an element to `(start, duration)` in samples on layer `new_layer_id`, or on its own
/// layer if that is not there.
fn move_element(cue: &mut Cue, element_id: u64, new_layer_id: u64, (start, duration): (u64, u64)) {
    let target_exists = cue.get_layer(new_layer_id).is_some();
    let found = cue.layers.iter_mut().find_map(|l| {
        let pos = l.elements.iter().position(|e| e.id == element_id)?;
        Some((l.id, l.elements.remove(pos)))
    });
    let Some((old_layer_id, mut element)) = found else {
        return;
    };
    let layer_id = if target_exists {
        new_layer_id
    } else {
        old_layer_id
    };
    element.layer_id = layer_id;
    element.start_time_samples = start;
    element.duration_samples = duration;
    if let Some(layer) = cue.get_layer_mut(layer_id) {
        layer.elements.push(element);
    }
}

/// Move a clip into element `new_element_id` at `offset` samples into it (see
/// [`move_target`]); if that element is not there, the clip stays where it was.
fn move_clip(cue: &mut Cue, clip_id: u64, new_element_id: u64, offset: u64) {
    let new_element_id = move_target(cue, clip_id, new_element_id);
    let Some(target) = find_element_mut(cue, new_element_id) else {
        return;
    };
    // Staying in the same element: update in place so clip indices stay put.
    if let Some(clip) = target.clips.iter_mut().find(|c| c.id == clip_id) {
        clip.element_offset_samples = offset;
        return;
    }
    let removed = cue
        .layers
        .iter_mut()
        .flat_map(|l| l.elements.iter_mut())
        .find_map(|e| e.remove_clip(clip_id));
    let Some(mut clip) = removed else {
        return;
    };
    clip.element_offset_samples = offset;
    if let Some(element) = find_element_mut(cue, new_element_id) {
        clip.element_id = new_element_id;
        element.add_clip(clip);
    }
}
