//! Edits to the session's parameter definitions and labelled values. (Values set to try
//! the rules with go straight to the engine: `set_parameter` and the like.)

use opentone_runtime::{AudioEngineHandle, EngineMessage, ParameterDef, ParameterInfo};

/// Give `name` a definition, or take it away (it then starts at 0 and takes any value);
/// with `continues`, as part of a drag's undo step.
pub fn define(
    engine: &mut AudioEngineHandle,
    name: &str,
    definition: Option<ParameterDef>,
    continues: bool,
) {
    if continues {
        engine.continue_undo_step();
    }
    engine.send(EngineMessage::DefineParameter {
        name: name.to_string(),
        definition,
    });
}

/// The definition a parameter without one is given first: starting at 0, over 0 to 1
/// widened to take in the value it has.
pub fn first_definition(parameter: &ParameterInfo) -> ParameterDef {
    let value = parameter.value;
    ParameterDef::new(0.0, value.min(0.0), value.max(1.0))
}

/// A range with `min` or `max` just moved (`moved_min` says which): the other end is pushed
/// along rather than crossed.
pub fn push_range(min: f32, max: f32, moved_min: bool) -> (f32, f32) {
    if moved_min {
        (min, max.max(min))
    } else {
        (min.min(max), max)
    }
}

/// The label "Add a label" adds: numbered after those there (and named as none of them is),
/// for the value set now.
pub fn new_label(parameter: &ParameterInfo, labels: &[(String, f32)]) -> (String, f32) {
    let names = labels.iter().map(|(name, _)| name.as_str());
    (super::banks::free_name("label", names), parameter.value)
}

/// Replace the labelled values of `name`; with `continues`, as part of a drag's undo step.
pub fn set_labels(
    engine: &mut AudioEngineHandle,
    name: &str,
    labels: Vec<(String, f32)>,
    continues: bool,
) {
    if continues {
        engine.continue_undo_step();
    }
    engine.send(EngineMessage::SetParameterLabels {
        name: name.to_string(),
        labels,
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parameter(value: f32) -> ParameterInfo {
        ParameterInfo {
            name: "p".into(),
            value,
            is_set: true,
            definition: None,
            is_read: true,
            labels: Vec::new(),
        }
    }

    #[test]
    fn a_first_definition_takes_in_the_value_set() {
        let def = first_definition(&parameter(3.0));
        assert_eq!((def.default, def.min, def.max), (0.0, 0.0, 3.0));
        let def = first_definition(&parameter(-2.0));
        assert_eq!((def.min, def.max), (-2.0, 1.0));
    }

    #[test]
    fn a_range_end_pushes_the_other_along() {
        assert_eq!(push_range(5.0, 2.0, true), (5.0, 5.0));
        assert_eq!(push_range(5.0, 2.0, false), (2.0, 2.0));
        assert_eq!(push_range(0.0, 2.0, true), (0.0, 2.0));
    }

    #[test]
    fn a_new_label_does_not_take_the_name_of_one_there() {
        // "label 1" deleted from three.
        let labels = vec![("label 2".to_string(), 0.5), ("label 3".to_string(), 0.7)];
        assert_eq!(new_label(&parameter(0.2), &labels).0, "label 4");
    }
}
