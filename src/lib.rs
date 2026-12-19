//! Real objects for simulated rooms: scanned and modelled things in their real size and weight, and
//! rooms furnished with them.

mod load;
mod room;

pub use load::{Object, Objects, default_folder};
pub use room::{Piece, RoomConfig, RoomLayout};
