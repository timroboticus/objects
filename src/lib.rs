//! Real objects for simulated rooms: scanned and modelled things in their real size and weight, and
//! rooms furnished with them.

mod built;
mod furnish;
mod interior;
mod inventory;
mod load;
mod made;
mod recipe;
mod room;
mod rules;
mod show;
mod variety;

pub use built::{Built, Cabinet, Fittings, Motion, Moving, Panel, Row, Stuff};
pub use furnish::FurnishConfig;
pub use interior::{
    Dirt, DirtZone, Door, Draped, Floor, Furniture, Garment, GarmentKind, Home, Interior, Leaf,
    Look, Lying, Opened, Reach, Rect, Scatter, Support, Surface, Sweep, Thing, Wall, Window,
};
pub use inventory::{Entry, Listed, Patch};
pub use load::{Balance, Object, Objects, Place, cache_folder, default_folder};
pub use recipe::{ROOM_TYPES, Recipe};
pub use room::{Piece, RoomConfig, RoomLayout};
pub use rules::{Presence, RULES, Violation, check, presence};
pub use show::anchored;
pub use variety::{VARIANTS, Variation};
