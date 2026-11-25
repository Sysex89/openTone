#[allow(clippy::module_inception)] // <name>/<name>.rs layout; items are re-exported below
pub mod bank;
pub mod info;

pub use bank::{Bank, BankCategory, BankId, LoadPriority};
pub use info::BankInfo;
