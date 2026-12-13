//! Conversion between project-level element behaviors and the parameter JSON used by the
//! export format and the runtime (`RuntimeElement::params` / `Element::behavior_params`).

use serde_json::{Map, Number, Value, json};

use crate::project::model::{
    CmpOp, ConditionPredicate, ConditionRule, ConditionStrategy, ConditionalSpec, CrossfadeSpec,
    ElementPlaybackMode, RandomSpec, SwitchOn, SwitchSpec,
};

/// Parameter JSON for a Random element's settings, or `None` if they are all defaults.
pub fn random_params(spec: &RandomSpec) -> Option<Value> {
    let mut obj = Map::new();
    if spec.shuffle {
        obj.insert("shuffle".into(), Value::Bool(true));
    }
    if let Some(n) = spec.avoid_last.filter(|&n| n != 1) {
        obj.insert("avoid_last".into(), Value::Number(n.into()));
    }
    if !spec.weights.is_empty() {
        obj.insert(
            "weights".into(),
            Value::Array(
                spec.weights
                    .iter()
                    .map(|&w| Number::from_f64(w as f64).map_or(Value::Null, Value::Number))
                    .collect(),
            ),
        );
    }
    if spec.remember {
        obj.insert("remember".into(), Value::Bool(true));
    }
    (!obj.is_empty()).then_some(Value::Object(obj))
}

/// A Random element's settings from its parameter JSON (inverse of [`random_params`]), or
/// `None` if they are all defaults.
pub fn random_spec(params: Option<&Value>) -> Option<RandomSpec> {
    let p = params?;
    let spec = RandomSpec {
        shuffle: p.get("shuffle").and_then(Value::as_bool).unwrap_or(false),
        avoid_last: p
            .get("avoid_last")
            .and_then(Value::as_u64)
            .map(|n| n.clamp(1, 8) as u8)
            .filter(|&n| n != 1),
        weights: p
            .get("weights")
            .and_then(Value::as_array)
            .map(|a| a.iter().map(|w| w.as_f64().unwrap_or(1.0) as f32).collect())
            .unwrap_or_default(),
        remember: p.get("remember").and_then(Value::as_bool).unwrap_or(false),
    };
    (spec != RandomSpec::default()).then_some(spec)
}

/// Length of the crossfade when a Conditional element's rules choose another clip partway
/// through a pass, in milliseconds, unless the element sets its own: short enough to keep a
/// change prompt, long enough not to click.
pub const DEFAULT_SWITCH_FADE_MS: u32 = 20;

/// Parameter JSON for a behavior, or `None` for behaviors without parameters.
pub fn behavior_params(mode: &ElementPlaybackMode) -> Option<Value> {
    match mode {
        ElementPlaybackMode::Crossfade(spec) => {
            let mut obj = Map::new();
            if let Some(curve) = &spec.curve {
                obj.insert("curve".into(), Value::String(curve.clone()));
            }
            Some(Value::Object(obj))
        }
        ElementPlaybackMode::Conditional(spec) => {
            let mut obj = Map::new();
            obj.insert(
                "strategy".into(),
                Value::String(strategy_name(&spec.strategy).into()),
            );
            if let Some(dc) = spec.default_clip {
                obj.insert("default_clip".into(), Value::Number(dc.into()));
            }
            obj.insert(
                "rules".into(),
                Value::Array(spec.rules.iter().map(rule_to_json).collect()),
            );
            let switch = &spec.switch;
            if let Some(ms) = switch.fade_ms {
                obj.insert("switch_fade_ms".into(), Value::Number(ms.into()));
            }
            if let Some(curve) = &switch.curve {
                obj.insert("switch_curve".into(), Value::String(curve.clone()));
            }
            if let Some(on) = switch.on {
                let name = match on {
                    SwitchOn::Now => "Now",
                    SwitchOn::NextPass => "NextPass",
                };
                obj.insert("switch_on".into(), Value::String(name.into()));
            }
            Some(Value::Object(obj))
        }
        ElementPlaybackMode::Sequential
        | ElementPlaybackMode::RoundRobin
        | ElementPlaybackMode::Random
        | ElementPlaybackMode::Unknown => None,
    }
}

/// Rebuild a behavior from its kind name (`"Sequential"`, `"RoundRobin"`, `"Random"`,
/// `"Crossfade"`, `"Conditional"`) and optional parameter JSON. Inverse of [`behavior_params`].
pub fn behavior_from_params(kind: &str, params: Option<&Value>) -> ElementPlaybackMode {
    match kind {
        "Sequential" => ElementPlaybackMode::Sequential,
        "RoundRobin" => ElementPlaybackMode::RoundRobin,
        "Random" => ElementPlaybackMode::Random,
        "Crossfade" => ElementPlaybackMode::Crossfade(CrossfadeSpec {
            curve: params
                .and_then(|p| p.get("curve"))
                .and_then(Value::as_str)
                .map(str::to_string),
        }),
        "Conditional" => {
            let p = params.cloned().unwrap_or(Value::Null);
            let strategy = match p.get("strategy").and_then(Value::as_str) {
                Some("Weighted") => ConditionStrategy::Weighted,
                Some("AllPass") => ConditionStrategy::AllPass,
                _ => ConditionStrategy::FirstMatch,
            };
            // A clip number too large for any clip names none (not one wrapped round to).
            let default_clip = p
                .get("default_clip")
                .and_then(Value::as_u64)
                .and_then(|v| u32::try_from(v).ok());
            let rules = p
                .get("rules")
                .and_then(Value::as_array)
                .map(|rules| rules.iter().filter_map(rule_from_json).collect())
                .unwrap_or_default();
            let switch = SwitchSpec {
                fade_ms: p
                    .get("switch_fade_ms")
                    .and_then(Value::as_u64)
                    .map(|ms| ms.min(u32::MAX as u64) as u32),
                curve: p
                    .get("switch_curve")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                on: match p.get("switch_on").and_then(Value::as_str) {
                    Some("Now") => Some(SwitchOn::Now),
                    Some("NextPass") => Some(SwitchOn::NextPass),
                    _ => None,
                },
            };
            ElementPlaybackMode::Conditional(ConditionalSpec {
                strategy,
                rules,
                default_clip,
                switch,
            })
        }
        _ => ElementPlaybackMode::Unknown,
    }
}

/// Convert the sample positions inside behavior parameters (the `PlayheadRange` bounds of
/// conditional rules) from `from` Hz to `to` Hz.
pub fn rescale_params(params: &mut Value, from: u32, to: u32) {
    if from == to || from == 0 {
        return;
    }
    let Some(rules) = params.get_mut("rules").and_then(Value::as_array_mut) else {
        return;
    };
    for rule in rules {
        let Some(pred) = rule.get_mut("predicate") else {
            continue;
        };
        if pred.get("kind").and_then(Value::as_str) != Some("PlayheadRange") {
            continue;
        }
        for bound in ["start", "end"] {
            if let Some(samples) = pred.get(bound).and_then(Value::as_u64) {
                let scaled = samples as u128 * to as u128 / from as u128;
                let scaled = u64::try_from(scaled).unwrap_or(u64::MAX);
                pred[bound] = Value::Number(scaled.into());
            }
        }
    }
}

fn strategy_name(s: &ConditionStrategy) -> &'static str {
    match s {
        ConditionStrategy::FirstMatch => "FirstMatch",
        ConditionStrategy::Weighted => "Weighted",
        ConditionStrategy::AllPass => "AllPass",
    }
}

fn op_name(op: &CmpOp) -> &'static str {
    match op {
        CmpOp::Lt => "Lt",
        CmpOp::Le => "Le",
        CmpOp::Eq => "Eq",
        CmpOp::Ge => "Ge",
        CmpOp::Gt => "Gt",
        CmpOp::Ne => "Ne",
    }
}

fn op_from_name(s: &str) -> CmpOp {
    match s {
        "Lt" => CmpOp::Lt,
        "Le" => CmpOp::Le,
        "Ge" => CmpOp::Ge,
        "Gt" => CmpOp::Gt,
        "Ne" => CmpOp::Ne,
        _ => CmpOp::Eq,
    }
}

fn f32_json(v: f32) -> Value {
    Number::from_f64(v as f64)
        .map(Value::Number)
        .unwrap_or(Value::Null)
}

fn rule_to_json(r: &ConditionRule) -> Value {
    let mut obj = Map::new();
    obj.insert("target_clip".into(), Value::Number(r.target_clip.into()));
    if let Some(w) = r.weight {
        obj.insert("weight".into(), f32_json(w));
    }
    if let Some(p) = r.priority {
        obj.insert("priority".into(), Value::Number(p.into()));
    }
    let pred = match &r.predicate {
        ConditionPredicate::Always => json!({"kind": "Always"}),
        ConditionPredicate::PlayheadRange { start, end } => {
            json!({"kind": "PlayheadRange", "start": start, "end": end})
        }
        ConditionPredicate::LoopCountModulo { modulo, equals } => {
            json!({"kind": "LoopCountModulo", "modulo": modulo, "equals": equals})
        }
        ConditionPredicate::RandomChance { probability } => {
            json!({"kind": "RandomChance", "probability": f32_json(*probability)})
        }
        ConditionPredicate::ExternalParamCmp { key, op, value } => {
            json!({"kind": "ExternalParamCmp", "key": key, "op": op_name(op), "value": f32_json(*value)})
        }
    };
    obj.insert("predicate".into(), pred);
    Value::Object(obj)
}

fn rule_from_json(v: &Value) -> Option<ConditionRule> {
    let pred = v.get("predicate")?;
    let u64_field = |k: &str| pred.get(k).and_then(Value::as_u64);
    // Too large to hold, it does not hold: the rule is left out, not wrapped round.
    let u32_field = |k: &str| u64_field(k).and_then(|x| u32::try_from(x).ok());
    let f32_field = |k: &str| pred.get(k).and_then(Value::as_f64).map(|x| x as f32);
    let predicate = match pred.get("kind").and_then(Value::as_str)? {
        "Always" => ConditionPredicate::Always,
        "PlayheadRange" => ConditionPredicate::PlayheadRange {
            start: u64_field("start")?,
            end: u64_field("end")?,
        },
        "LoopCountModulo" => ConditionPredicate::LoopCountModulo {
            modulo: u32_field("modulo")?,
            equals: u32_field("equals")?,
        },
        "RandomChance" => ConditionPredicate::RandomChance {
            probability: f32_field("probability")?,
        },
        "ExternalParamCmp" => ConditionPredicate::ExternalParamCmp {
            key: pred.get("key").and_then(Value::as_str)?.to_string(),
            op: op_from_name(pred.get("op").and_then(Value::as_str).unwrap_or("Eq")),
            value: f32_field("value")?,
        },
        _ => return None,
    };
    Some(ConditionRule {
        predicate,
        target_clip: u32::try_from(v.get("target_clip").and_then(Value::as_u64)?).ok()?,
        weight: v.get("weight").and_then(Value::as_f64).map(|x| x as f32),
        // Above the highest priority: the highest.
        priority: v
            .get("priority")
            .and_then(Value::as_u64)
            .map(|x| u8::try_from(x).unwrap_or(u8::MAX)),
    })
}
