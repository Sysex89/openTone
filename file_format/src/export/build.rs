use anyhow::{Result, anyhow};
use crate::{
    diagnostics::ExportDiagnostic,
    project::model::{Project, ElementPlaybackMode, CrossfadeSpec, ConditionalSpec, ConditionStrategy, ConditionPredicate, ConditionRule},
    export::model::{
        RuntimeSession, RuntimeBank, RuntimeCue, RuntimeLayer, RuntimeElement, RuntimeClip, RuntimeAssetRef, RuntimePlaybackMode
    },
    version::CURRENT_EXPORT_VERSION,
    keys::{AssetKey, CueKey, ElementKey, ClipKey, hash_str},
};
use std::collections::{HashSet};

pub struct ExportOptions {
    pub target_sample_rate: u32,
    pub deterministic_seed: u64,
    pub include_debug_names: bool,
}
impl Default for ExportOptions { fn default() -> Self { Self { target_sample_rate: 48_000, deterministic_seed: 0, include_debug_names: true } } }

pub struct ExportArtifact { pub session: RuntimeSession, pub diagnostics: Vec<ExportDiagnostic> }

/// Build an optimized runtime representation from a Project model.
pub fn build_export(project: &Project, opts: &ExportOptions) -> Result<ExportArtifact> {
    if project.session.sample_rate == 0 { return Err(anyhow!("Project sample rate is zero")); }

    let mut diagnostics: Vec<ExportDiagnostic> = Vec::new();

    // 1. Asset collection (union of declared assets + clip references)
    let mut asset_paths: HashSet<String> = HashSet::new();
    for a in &project.assets { asset_paths.insert(a.path.clone()); }
    for bank in &project.session.banks {
        for cue in &bank.cues { for layer in &cue.layers { for el in &layer.elements { for clip in &el.clips { asset_paths.insert(clip.asset_path.clone()); }}}}
    }
    let mut asset_refs: Vec<RuntimeAssetRef> = asset_paths.iter()
        .map(|p| RuntimeAssetRef { key: AssetKey::from_path(p), original_name: opts.include_debug_names.then(|| file_name(p)) })
        .collect();
    // Deterministic ordering
    asset_refs.sort_by_key(|a| a.key.0);

    // 2. Banks & cues pass (assign keys & flatten cues)
    let mut runtime_banks: Vec<RuntimeBank> = Vec::new();
    let mut runtime_cues: Vec<RuntimeCue> = Vec::new();

    for (bank_index, bank) in project.session.banks.iter().enumerate() {
        let mut cue_keys: Vec<CueKey> = Vec::new();
        for (cue_index, cue) in bank.cues.iter().enumerate() {
            let cue_key = CueKey(hash_str(&format!("cue:{}:{}:{}", bank_index, cue_index, cue.name)));
            let (layers, max_len, mut cue_diags) = build_layers_for_cue(cue, project.session.sample_rate, opts);
            diagnostics.append(&mut cue_diags);
            if layers.is_empty() {
                diagnostics.push(ExportDiagnostic::warning("EMPTY_CUE", format!("Cue '{}' has no layers", cue.name)));
            }
            let loop_enabled = cue.loop_enabled.unwrap_or(false);
            let loop_start = cue.loop_start.unwrap_or(0);
            let loop_end = cue.loop_end.unwrap_or(max_len);
            let sanitized_end = if loop_end <= loop_start { loop_start + 1 } else { loop_end };
            runtime_cues.push(RuntimeCue { key: cue_key, layers, max_length_samples: max_len, loop_enabled, loop_start, loop_end: sanitized_end });
            cue_keys.push(cue_key);
        }
        runtime_banks.push(RuntimeBank { name: opts.include_debug_names.then(|| bank.name.clone()), cue_keys });
    }

    // 3. Sample rate handling / ratio diagnostics
    if project.session.sample_rate != opts.target_sample_rate {
        diagnostics.push(ExportDiagnostic::info(
            "SAMPLE_RATE_ADJUST",
            format!(
                "Project sample_rate={} differs from export target {}. Resample ratios computed per clip.",
                project.session.sample_rate, opts.target_sample_rate
            ),
        ));
    }

    // 4. Manifest hash (simple aggregate hash of asset keys + cue keys)
    let mut manifest_hasher: u64 = 0xcbf29ce484222325; // FNV offset basis style seed
    for a in &asset_refs { manifest_hasher = hash_mix(manifest_hasher, a.key.0); }
    for c in &runtime_cues { manifest_hasher = hash_mix(manifest_hasher, c.key.0); }

    let session = RuntimeSession {
        version: CURRENT_EXPORT_VERSION,
        sample_rate: opts.target_sample_rate,
        banks: runtime_banks,
        cues: runtime_cues,
        assets: asset_refs,
        manifest_hash: manifest_hasher,
        extensions: None,
    };

    Ok(ExportArtifact { session, diagnostics })
}

fn build_layers_for_cue(
    cue: &crate::project::model::ProjectCue,
    project_sample_rate: u32,
    opts: &ExportOptions,
) -> (Vec<RuntimeLayer>, u64, Vec<ExportDiagnostic>) {
    let mut diags = Vec::new();
    let mut layers_out = Vec::new();
    let mut cue_max_len: u64 = 0;
    for (layer_index, layer) in cue.layers.iter().enumerate() {
        let mut elements_out = Vec::new();
        for (el_index, element) in layer.elements.iter().enumerate() {
            let el_key = ElementKey(hash_str(&format!("el:{}:{}:{}:{}", cue.name, layer_index, el_index, element.name)));
            let mut clips_out = Vec::new();
            for (clip_index, clip) in element.clips.iter().enumerate() {
                let clip_key = ClipKey(hash_str(&format!("clip:{}:{}:{}:{}:{}", cue.name, layer_index, el_index, clip_index, clip.name)));
                let absolute_start = element.start_time_samples + clip.element_offset_samples;
                let nominal_end = absolute_start + clip.length_samples;
                let element_end = element.start_time_samples + element.duration_samples;
                let mut used_length = clip.length_samples;
                if nominal_end > element_end {
                    // Trim to element boundary
                    let trimmed = nominal_end - element_end;
                    used_length -= trimmed;
                    diags.push(ExportDiagnostic::warning(
                        "CLIP_TRIMMED",
                        format!(
                            "Clip '{}' exceeded element duration; trimmed by {} samples",
                            clip.name, trimmed
                        ),
                    ));
                }
                cue_max_len = cue_max_len.max(absolute_start + used_length);
                let resample_ratio = project_sample_rate as f32 / opts.target_sample_rate as f32;
                clips_out.push(RuntimeClip {
                    key: clip_key,
                    asset_key: AssetKey::from_path(&clip.asset_path),
                    start_samples: absolute_start,
                    length_samples: used_length,
                    resample_ratio,
                    gain_db: clip.gain_db.unwrap_or(0.0),
                });
            }
            if clips_out.is_empty() {
                diags.push(ExportDiagnostic::info(
                    "NO_CLIPS",
                    format!("Element '{}' has no clips", element.name),
                ));
            }
            let (behavior, params_opt) = map_behavior(&element.behavior, &mut diags);
            elements_out.push(RuntimeElement { key: el_key, behavior, clips: clips_out, params: params_opt });
        }
        layers_out.push(RuntimeLayer { elements: elements_out });
    }
    (layers_out, cue_max_len, diags)
}

fn map_behavior(src: &ElementPlaybackMode, diags: &mut Vec<ExportDiagnostic>) -> (RuntimePlaybackMode, Option<serde_json::Value>) {
    match src {
        ElementPlaybackMode::Sequential => (RuntimePlaybackMode::Sequential, None),
        ElementPlaybackMode::RoundRobin => (RuntimePlaybackMode::RoundRobin, None),
        ElementPlaybackMode::Random => (RuntimePlaybackMode::Random, None),
        ElementPlaybackMode::Crossfade(spec) => {
            let mut json = serde_json::Map::new();
            if let Some(curve) = &spec.curve { json.insert("curve".to_string(), serde_json::Value::String(curve.clone())); }
            (RuntimePlaybackMode::Crossfade, Some(serde_json::Value::Object(json)))
        }
        ElementPlaybackMode::Conditional(spec) => {
            // Basic validation & translation to JSON blob (runtime will compile later)
            if spec.rules.is_empty() {
                diags.push(ExportDiagnostic::warning("EMPTY_CONDITIONAL_RULES", "Conditional element has no rules; it will be silent unless default_clip is set"));
            }
            let mut json = serde_json::Map::new();
            json.insert("strategy".to_string(), serde_json::Value::String(format!("{:?}", spec.strategy)));
            if let Some(dc) = spec.default_clip { json.insert("default_clip".to_string(), serde_json::Value::Number(dc.into())); }
            let rules_json: Vec<serde_json::Value> = spec.rules.iter().map(|r| rule_to_json(r)).collect();
            json.insert("rules".to_string(), serde_json::Value::Array(rules_json));
            (RuntimePlaybackMode::Conditional, Some(serde_json::Value::Object(json)))
        }
        ElementPlaybackMode::Unknown => {
            diags.push(ExportDiagnostic::warning(
                "UNKNOWN_BEHAVIOR",
                "Unknown project behavior; defaulting to Sequential",
            ));
            (RuntimePlaybackMode::Sequential, None)
        }
    }
}

fn rule_to_json(r: &ConditionRule) -> serde_json::Value {
    use serde_json::{json};
    let mut obj = serde_json::Map::new();
    obj.insert("target_clip".to_string(), serde_json::Value::Number(r.target_clip.into()));
    if let Some(w) = r.weight { obj.insert("weight".to_string(), serde_json::Value::Number(serde_json::Number::from_f64(w as f64).unwrap())); }
    if let Some(p) = r.priority { obj.insert("priority".to_string(), serde_json::Value::Number(p.into())); }
    // Serialize predicate
    let pred = match &r.predicate {
        ConditionPredicate::Always => json!({"kind":"Always"}),
        ConditionPredicate::PlayheadRange { start, end } => json!({"kind":"PlayheadRange","start":start,"end":end}),
        ConditionPredicate::LoopCountModulo { modulo, equals } => json!({"kind":"LoopCountModulo","modulo":modulo,"equals":equals}),
        ConditionPredicate::RandomChance { probability } => json!({"kind":"RandomChance","probability":probability}),
        ConditionPredicate::ExternalParamCmp { key, op, value } => json!({"kind":"ExternalParamCmp","key":key,"op":format!("{:?}", op),"value":value}),
    };
    obj.insert("predicate".to_string(), pred);
    serde_json::Value::Object(obj)
}

fn hash_mix(acc: u64, v: u64) -> u64 { acc.rotate_left(5) ^ v.wrapping_mul(0x517cc1b727220a95) }

fn file_name(path: &str) -> String {
    std::path::Path::new(path)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(path)
        .to_string()
}
