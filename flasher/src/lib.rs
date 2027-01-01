//! Reuse the hub's encrypted sessions without starting its HTTP server or radio workers.
// The hub workspace runs these modules' tests with its simulator and transport workers.
#![cfg(not(test))]
#![forbid(unsafe_code)]
use watra_json::{self as json, map};

#[path = "../../hub/src/core.rs"]
pub mod core;
#[path = "../../hub/src/flash.rs"]
pub mod flash;
#[path = "../../hub/src/store.rs"]
pub mod store;
#[path = "../../hub/src/update.rs"]
pub mod update;
