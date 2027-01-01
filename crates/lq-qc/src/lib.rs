//! `lq-qc` — sandboxed QuakeC (`progs.dat` v6) bytecode VM with instruction budgets.

pub mod progs;
pub mod vm;

pub use progs::{ProgsDat, QcDef, QcError, QcFunction, QcStatement};
pub use vm::{Edict, QcVm, DEFAULT_INSN_BUDGET};
