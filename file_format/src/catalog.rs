//! Lightweight read-only catalog of named entities in an openTone session (banks, cues,
//! mixer buses, state groups, and parameters), for host editors to populate pickers and run
//! cross-reference checks without reaching into format internals.

use crate::export::model::RuntimeSession;
use crate::project::model::Project;

/// A bank's name and the names of the cues it contains, in order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BankCatalog {
    pub name: String,
    pub cues: Vec<String>,
}

/// A state group's name and the names of its states, in order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StateGroupCatalog {
    pub name: String,
    pub states: Vec<String>,
}

/// Read-only index of the named items in a project, runtime export, or live editor session.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionCatalog {
    pub banks: Vec<BankCatalog>,
    pub buses: Vec<String>,
    pub state_groups: Vec<StateGroupCatalog>,
    pub parameters: Vec<String>,
}

impl SessionCatalog {
    /// Build a catalog from an editable [`Project`].
    pub fn from_project(project: &Project) -> Self {
        let banks = project
            .session
            .banks
            .iter()
            .map(|bank| BankCatalog {
                name: bank.name.clone(),
                cues: bank.cues.iter().map(|c| c.name.clone()).collect(),
            })
            .collect();
        let state_groups = project
            .session
            .state_groups
            .iter()
            .map(|group| StateGroupCatalog {
                name: group.name.clone(),
                states: group.states.iter().map(|s| s.name.clone()).collect(),
            })
            .collect();
        let parameters = project
            .session
            .parameters
            .iter()
            .map(|p| p.name.clone())
            .collect();
        let buses = project
            .session
            .buses
            .iter()
            .map(|b| b.name.clone())
            .collect();
        Self {
            banks,
            buses,
            state_groups,
            parameters,
        }
    }

    /// Build a catalog from a compiled [`RuntimeSession`]. Banks or cues whose debug names
    /// were stripped on export are skipped.
    pub fn from_runtime(session: &RuntimeSession) -> Self {
        let banks = session
            .banks
            .iter()
            .filter_map(|bank| {
                let name = bank.name.clone()?;
                let cues = bank
                    .cue_keys
                    .iter()
                    .filter_map(|key| {
                        session
                            .cues
                            .iter()
                            .find(|c| c.key == *key)
                            .and_then(|c| c.name.clone())
                    })
                    .collect();
                Some(BankCatalog { name, cues })
            })
            .collect();
        let state_groups = session
            .state_groups
            .iter()
            .map(|group| StateGroupCatalog {
                name: group.name.clone(),
                states: group.states.iter().map(|(s, _)| s.clone()).collect(),
            })
            .collect();
        let parameters = session.parameters.iter().map(|p| p.name.clone()).collect();
        let buses = session.buses.iter().map(|b| b.name.clone()).collect();
        Self {
            banks,
            buses,
            state_groups,
            parameters,
        }
    }

    /// Names of all banks in the catalog.
    pub fn bank_names(&self) -> impl Iterator<Item = &str> {
        self.banks.iter().map(|b| b.name.as_str())
    }

    /// Names of the cues in `bank`, or empty if no bank has that name.
    pub fn cue_names<'a>(&'a self, bank: &str) -> impl Iterator<Item = &'a str> {
        self.banks
            .iter()
            .find(|b| b.name == bank)
            .into_iter()
            .flat_map(|b| b.cues.iter().map(String::as_str))
    }

    /// Every `(bank_name, cue_name)` pair in the catalog.
    pub fn all_cues(&self) -> impl Iterator<Item = (&str, &str)> {
        self.banks
            .iter()
            .flat_map(|b| b.cues.iter().map(move |c| (b.name.as_str(), c.as_str())))
    }

    /// Names of all mixer buses in the catalog.
    pub fn bus_names(&self) -> impl Iterator<Item = &str> {
        self.buses.iter().map(String::as_str)
    }

    /// Names of all state groups in the catalog.
    pub fn state_group_names(&self) -> impl Iterator<Item = &str> {
        self.state_groups.iter().map(|g| g.name.as_str())
    }

    /// Names of the states in `group`, or empty if no state group has that name.
    pub fn state_names<'a>(&'a self, group: &str) -> impl Iterator<Item = &'a str> {
        self.state_groups
            .iter()
            .find(|g| g.name == group)
            .into_iter()
            .flat_map(|g| g.states.iter().map(String::as_str))
    }

    /// Names of all parameters in the catalog.
    pub fn parameter_names(&self) -> impl Iterator<Item = &str> {
        self.parameters.iter().map(String::as_str)
    }

    pub fn has_bank(&self, name: &str) -> bool {
        self.banks.iter().any(|b| b.name == name)
    }

    pub fn has_cue(&self, bank: &str, cue: &str) -> bool {
        self.banks
            .iter()
            .any(|b| b.name == bank && b.cues.iter().any(|c| c == cue))
    }

    pub fn has_bus(&self, name: &str) -> bool {
        self.buses.iter().any(|b| b == name)
    }

    pub fn has_state_group(&self, name: &str) -> bool {
        self.state_groups.iter().any(|g| g.name == name)
    }

    pub fn has_state(&self, group: &str, state: &str) -> bool {
        self.state_groups
            .iter()
            .any(|g| g.name == group && g.states.iter().any(|s| s == state))
    }

    pub fn has_parameter(&self, name: &str) -> bool {
        self.parameters.iter().any(|p| p == name)
    }
}

impl Project {
    /// Lightweight read-only catalog of banks, cues, buses, state groups, and parameters.
    pub fn catalog(&self) -> SessionCatalog {
        SessionCatalog::from_project(self)
    }
}

impl RuntimeSession {
    /// Lightweight read-only catalog of banks, cues, buses, state groups, and parameters.
    pub fn catalog(&self) -> SessionCatalog {
        SessionCatalog::from_runtime(self)
    }
}
