//! Platform-independent scope logic: geometry, traffic state and sector data.

pub mod geo;
pub mod sector;
pub mod store;
pub mod tag;

pub use geo::{LatLon, Projection, View};
pub use sector::SectorData;
pub use store::{Track, TrafficStore};
