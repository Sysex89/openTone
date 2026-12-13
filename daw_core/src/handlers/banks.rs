//! Edits to the session's banks and cues, and which cue the editor shows, as the bank list
//! makes them.

use opentone_runtime::{AudioEngineHandle, BankId, BankInfo, CueId, EngineMessage, LoadPriority};

use crate::state::DawState;

/// `"{prefix} {n}"`, numbered one past how many names `taken` holds, or higher where that
/// name is taken. A game finds banks, cues and states by name, so a new one must not take a
/// name already there.
pub fn free_name<'a>(prefix: &str, taken: impl IntoIterator<Item = &'a str> + Clone) -> String {
    let count = taken.clone().into_iter().count();
    (count + 1..)
        .map(|n| format!("{prefix} {n}"))
        .find(|name| !taken.clone().into_iter().any(|t| t == name))
        .expect("some number is free")
}

/// Add an empty bank, named "Bank n" (see [`free_name`]).
pub fn create_bank(state: &DawState, engine: &mut AudioEngineHandle) {
    let name = free_name("Bank", state.banks.iter().map(|b| b.name.as_str()));
    engine.send(EngineMessage::CreateBank {
        name,
        load_priority: LoadPriority::Essential,
    });
}

/// Add an empty cue to `bank`, named "Cue n" (see [`free_name`]).
pub fn create_cue(engine: &mut AudioEngineHandle, bank: &BankInfo) {
    let name = free_name("Cue", bank.cue_infos.iter().map(|c| c.name.as_str()));
    engine.send(EngineMessage::CreateCue {
        bank_id: bank.id,
        name,
    });
}

/// Show the cue `cue_id` of bank `bank_id` (no cue, for an empty bank), and have the engine
/// play and edit it. What was selected in the cue shown before is let go, and any menu or
/// drag under way in it ends.
pub fn show_cue(
    state: &mut DawState,
    engine: &mut AudioEngineHandle,
    bank_id: BankId,
    cue_id: Option<CueId>,
) {
    state.current_bank_id = Some(bank_id);
    state.current_cue_id = cue_id;
    engine.send(match cue_id {
        Some(cue_id) => EngineMessage::SelectCue { bank_id, cue_id },
        None => EngineMessage::ClearActiveCue,
    });
    state.clear_selection();
    state.cancel_interactions();
    state.sync_loop_from_current_cue();
}

pub fn delete_bank(engine: &mut AudioEngineHandle, bank_id: BankId) {
    engine.send(EngineMessage::DeleteBank(bank_id));
}

pub fn delete_cue(engine: &mut AudioEngineHandle, bank_id: BankId, cue_id: CueId) {
    engine.send(EngineMessage::DeleteCue { bank_id, cue_id });
}

pub fn duplicate_cue(engine: &mut AudioEngineHandle, bank_id: BankId, cue_id: CueId) {
    engine.send(EngineMessage::DuplicateCue { bank_id, cue_id });
}

/// Load `bank`'s audio if it is unloaded, or free it if it is loaded.
pub fn toggle_loaded(engine: &mut AudioEngineHandle, bank: &BankInfo) {
    engine.send(if bank.is_loaded {
        EngineMessage::UnloadBank(bank.id)
    } else {
        EngineMessage::LoadBank(bank.id)
    });
}

pub fn set_load_priority(
    engine: &mut AudioEngineHandle,
    bank_id: BankId,
    load_priority: LoadPriority,
) {
    engine.send(EngineMessage::SetBankLoadPriority {
        bank_id,
        load_priority,
    });
}

/// Rename a bank to `name`, trimmed. Returns the name it got: numbered if another bank has
/// it (see [`opentone_runtime::unique_name`]), and none for a blank name, which is refused.
pub fn rename_bank(engine: &mut AudioEngineHandle, bank_id: BankId, name: &str) -> Option<String> {
    let name = name.trim();
    if name.is_empty() {
        return None;
    }
    engine.send(EngineMessage::RenameBank {
        bank_id,
        new_name: name.to_string(),
    });
    engine.session().get_bank(bank_id).map(|b| b.name.clone())
}

/// Rename a cue to `name`, trimmed. Returns the name it got: numbered if another cue of
/// its bank has it, and none for a blank name, which is refused.
pub fn rename_cue(
    engine: &mut AudioEngineHandle,
    bank_id: BankId,
    cue_id: CueId,
    name: &str,
) -> Option<String> {
    let name = name.trim();
    if name.is_empty() {
        return None;
    }
    engine.send(EngineMessage::RenameCue {
        bank_id,
        cue_id,
        new_name: name.to_string(),
    });
    let bank = engine.session().get_bank(bank_id)?;
    bank.get_cue(cue_id).map(|c| c.name.clone())
}

/// What the status bar says of a rename to `wanted` that gave the name `got`, if it was
/// numbered for being taken.
pub fn numbered_note(wanted: &str, got: &str) -> Option<String> {
    let wanted = wanted.trim();
    (got != wanted).then(|| format!("\"{wanted}\" is taken: named it \"{got}\""))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_name_skips_those_taken() {
        assert_eq!(free_name("Bank", []), "Bank 1");
        assert_eq!(free_name("Cue", ["Default Cue"]), "Cue 2");
        // "Bank 1" was deleted: the count gives "Bank 2", which is taken.
        assert_eq!(free_name("Bank", ["Bank 2"]), "Bank 3");
        assert_eq!(free_name("Cue", ["Cue 3", "Cue 4", "Intro"]), "Cue 5");
    }

    #[test]
    fn a_numbered_rename_is_said_and_another_is_not() {
        assert_eq!(
            numbered_note(" Intro ", "Intro 2").as_deref(),
            Some("\"Intro\" is taken: named it \"Intro 2\"")
        );
        assert_eq!(numbered_note("Intro", "Intro"), None);
    }
}
