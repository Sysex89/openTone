//! Conversion between project-level element behaviors and the parameter JSON used by the
//! export format and the runtime (`RuntimeElement::params` / `Element::behavior_params`).

use serde_json::{Map, Number, Value, json};

use crate::project::model::{
    CmpOp, ConditionPredicate, ConditionRule, ConditionStrategy, ConditionalSpec, CrossfadeSpec,
    ElementPlaybackMode,
};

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
            let default_clip = p
                .get("default_clip")
                .and_then(Value::as_u64)
                .map(|v| v as u32);
            let rules = p
                .get("rules")
                .and_then(Value::as_array)
                .map(|rules| rules.iter().filter_map(rule_from_json).collect())
                .unwrap_or_default();
            ElementPlaybackMode::Conditional(ConditionalSpec {
                strategy,
                rules,
                default_clip,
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
                let scaled = (samples as u128 * to as u128 / from as u128) as u64;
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
    let f32_field = |k: &str| pred.get(k).and_then(Value::as_f64).map(|x| x as f32);
    let predicate = match pred.get("kind").and_then(Value::as_str)? {
        "Always" => ConditionPredicate::Always,
        "PlayheadRange" => ConditionPredicate::PlayheadRange {
            start: u64_field("start")?,
            end: u64_field("end")?,
        },
        "LoopCountModulo" => ConditionPredicate::LoopCountModulo {
            modulo: u64_field("modulo")? as u32,
            equals: u64_field("equals")? as u32,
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
        target_clip: v.get("target_clip").and_then(Value::as_u64)? as u32,
        weight: v.get("weight").and_then(Value::as_f64).map(|x| x as f32),
        priority: v.get("priority").and_then(Value::as_u64).map(|x| x as u8),
    })
}
