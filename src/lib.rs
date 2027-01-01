//! Vargo: drop-in Cargo build accelerator with sound hardlink CAS, live RAM Guard,
//! cold-build tuning, and automatic fast-linker selection.

pub mod cargo_config;
pub mod cargo_driver;
mod cargo_toml_scan;
pub mod cas;
pub mod changed;
pub mod cli;
pub mod db;
pub mod doctor;
pub mod linker;
pub mod ram_guard;
pub mod wrapper;
