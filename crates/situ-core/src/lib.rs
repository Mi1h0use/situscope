//! Platform-independent scope logic: geometry, traffic state and sector data.

pub mod asr;
pub mod ese;
pub mod geo;
pub mod lists;
pub mod sector;
pub mod store;
pub mod symbology;
pub mod text;

pub use geo::{LatLon, Projection, View};
pub use sector::SectorData;
pub use store::{Track, TrafficStore};
