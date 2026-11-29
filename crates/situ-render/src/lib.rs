//! Turns the traffic picture into pixels in two steps: [`scope::build`]
//! produces a backend-independent [`DisplayList`], and [`raster::Rasterizer`]
//! paints it with a CPU rasteriser. Keeping the list in between means the
//! scope logic can be tested without pixels and the backend can be swapped.

pub mod display_list;
pub mod raster;
pub mod scope;

pub use display_list::{Color, DisplayList, Item};
pub use raster::Rasterizer;
pub use scope::{AltitudeFilter, Hit, PreparedSector, Style};
pub use tiny_skia;
