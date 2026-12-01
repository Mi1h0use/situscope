//! Turns the traffic picture into pixels in two steps: [`scope::build`]
//! produces a backend-independent [`DisplayList`], and [`raster::Rasterizer`]
//! paints it with a CPU rasteriser. Keeping the list in between means the
//! scope logic can be tested without pixels and the backend can be swapped.

pub mod chrome;
pub mod display_list;
pub mod es_popup;
pub mod fonts;
pub mod lists;
pub mod raster;
pub mod scope;
pub mod situ;
pub mod situ_menu;

pub use display_list::{Color, DisplayList, Item};
pub use raster::Rasterizer;
pub use scope::{PreparedSector, Style};
pub use tiny_skia;
