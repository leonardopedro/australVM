//! The `.avm` cell layout lives in `avm-manifest` (the shared signature
//! layer), so a host such as umbrella can build a cell without depending on
//! the executor's crate graph. This module keeps the `avm_exec::cell_builder`
//! path every existing caller uses.
pub use avm_manifest::cell_builder::*;
