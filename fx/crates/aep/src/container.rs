//! The `.aep` / `.aepx` container and its typed view come from `craft-aep`; only the tables that map
//! After Effects effects and layer styles onto Lens Kinema's are kept here.

pub mod effect_map;
pub mod style_map;

pub use craft_aep::*;
