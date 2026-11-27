//! aliasos-screensaver: a native Wayland screensaver for aliasOS.
//!
//! The library holds everything testable without a display (effects, grid,
//! theme, mark, rendering, pacing); `overlay` is the Wayland front end.

#![forbid(unsafe_code)]

pub mod args;
pub mod bits;
pub mod effects;
pub mod font;
pub mod grid;
pub mod headless;
pub mod mark;
pub mod overlay;
pub mod pacing;
pub mod raster;
pub mod render;
pub mod rng;
pub mod scene;
pub mod startup;
pub mod theme;
