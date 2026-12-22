//! Recipes for rooms, read from RON files in `rooms/`: sizes, doors and windows, furniture and
//! how it is grouped, what lies about and where it belongs, and where dirt collects.

use serde::Deserialize;

use crate::built::{Fittings, Row, Stuff};
use crate::interior::{Dirt, GarmentKind};

/// A room type. See `rooms/living.ron` for an example.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Recipe {
    pub name: String,
    /// Smallest, typical and largest floor area.
    pub area_m2: (f32, f32, f32),
    pub short_m: (f32, f32),
    pub long_m: (f32, f32),
    /// Long side over short side.
    pub aspect: (f32, f32),
    /// Chance of an L-shaped floor.
    pub l_shape: f32,
    pub doors: Doors,
    pub windows: Windows,
    /// Chance of a radiator under each window.
    pub radiator: f32,
    #[serde(default)]
    pub kitchen: Option<Kitchen>,
    pub furniture: Vec<Item>,
    /// Things that stand where they belong, also in a tidy room.
    #[serde(default)]
    pub decor: Vec<Decor>,
    pub mess: Vec<Mess>,
    /// Loose things in a messy room, all items together (rule M7).
    pub messy_total: (u32, u32),
    /// Most dirt over the floor on average, g/m² (rule M8).
    #[serde(default = "mean_dirt")]
    pub max_mean_g_m2: f32,
    pub dirt: Vec<Zone>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Doors {
    pub count: (u8, u8),
    /// Chance that one of them is an opening without a leaf.
    #[serde(default)]
    pub doorless: f32,
    #[serde(default = "opening")]
    pub opening_m: (f32, f32),
    /// A hall: one front door, and the doors to other rooms open away from it.
    #[serde(default)]
    pub hall: bool,
}

fn opening() -> (f32, f32) {
    (0.9, 1.4)
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Windows {
    pub count: (u8, u8),
    /// Chance that the room has any.
    #[serde(default = "one")]
    pub chance: f32,
    pub width_m: (f32, f32),
    pub sill_m: (f32, f32),
    pub head_m: (f32, f32),
    /// Glass area per floor area, at least.
    #[serde(default)]
    pub glass_share: f32,
}

fn one() -> f32 {
    1.0
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Kitchen {
    /// Weights of a run along one wall, an L, two rows facing each other and a U.
    pub shapes: (f32, f32, f32, f32),
    pub counter_m: (f32, f32),
    pub depth_m: (f32, f32),
    pub dishwasher: f32,
    pub wall_cabinets: f32,
    pub pantry: f32,
    pub fittings: Fittings,
}

/// A piece of furniture, or several of a kind.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Item {
    pub name: String,
    pub p: f32,
    #[serde(default = "one_of")]
    pub n: (u8, u8),
    /// What it can be, with weights.
    pub looks: Vec<(f32, Make)>,
    pub place: Spot,
    /// Where it goes when `place` has no room for it.
    #[serde(default)]
    pub or: Option<Spot>,
    /// Hung on the wall with its bottom this high, such as a mirror.
    #[serde(default)]
    pub hung_m: Option<(f32, f32)>,
    /// What a detector trained on COCO calls it, or our own name. Objects bring theirs.
    #[serde(default)]
    pub class: Option<String>,
    /// Only if all of these are in the room.
    #[serde(default)]
    pub with: Vec<String>,
    /// Only if none of these are.
    #[serde(default)]
    pub without: Vec<String>,
    /// Homes that it is, such as `bookshelf`.
    #[serde(default)]
    pub homes: Vec<String>,
    /// Back to a wall (rule F2).
    #[serde(default)]
    pub wall: bool,
}

fn one_of() -> (u8, u8) {
    (1, 1)
}

/// How a piece is made: downloaded, or built of panels to sizes drawn from ranges.
#[derive(Clone, Debug, Deserialize)]
pub enum Make {
    /// One of these objects.
    Object(Vec<String>),
    Cabinet {
        w: (f32, f32),
        h: (f32, f32),
        d: (f32, f32),
        #[serde(default)]
        plinth: f32,
        #[serde(default)]
        legs: bool,
        rows: Vec<(Row, f32)>,
        #[serde(default)]
        fittings: Fittings,
        #[serde(default)]
        top: bool,
        #[serde(default = "yes")]
        back: bool,
        #[serde(default)]
        fixed: bool,
    },
    Table {
        w: (f32, f32),
        d: (f32, f32),
        h: (f32, f32),
    },
    Bed {
        widths: Vec<f32>,
        length: f32,
        top: (f32, f32),
    },
    /// A flat screen: diagonal in inches, smallest, typical and largest; height of its foot.
    Screen {
        inches: (f32, f32, f32),
        foot: f32,
    },
    Tub {
        w: (f32, f32),
        h: (f32, f32),
        d: (f32, f32),
        stuff: Stuff,
        #[serde(default)]
        lid: bool,
    },
    Bench {
        w: (f32, f32),
        h: (f32, f32),
        d: (f32, f32),
    },
    OfficeChair,
    FloorLamp {
        h: (f32, f32),
    },
    CoatRail {
        w: (f32, f32),
        h: (f32, f32),
    },
    /// Flat on the floor: one of these sizes (width, depth) and a thickness.
    Mat {
        sizes: Vec<(f32, f32)>,
        thick: (f32, f32),
    },
}

fn mean_dirt() -> f32 {
    1.5
}

fn yes() -> bool {
    true
}

/// Where a piece goes.
#[derive(Clone, Debug, Deserialize)]
pub enum Spot {
    /// Its back to a wall.
    Wall,
    /// Its back to a wall, in a corner.
    Corner,
    /// Anywhere.
    Free,
    /// Its back to the wall that a piece faces, at this distance between their fronts.
    Facing { of: String, distance: (f32, f32) },
    /// In front of a piece, facing it, with this gap between their fronts.
    FrontOf { of: String, gap: (f32, f32) },
    /// Beside a piece, with this gap, its front level with the piece's back (`head`) or front.
    Beside {
        of: String,
        gap: (f32, f32),
        #[serde(default)]
        head: bool,
    },
    /// Chairs around a table.
    Around { of: String },
    /// Under a piece, flat (a rug under a coffee table and the front of the sofa) or beside its
    /// knee space (a pedestal under a desk).
    Under { of: String },
    /// On top of a piece.
    On { of: String },
    /// Its back to a wall, within this distance of the room's first door.
    NearDoor { within: f32 },
    /// Inside the front door, against its swing edge.
    AtDoor,
    /// In the middle of the free floor.
    Middle,
    /// Its back to a wall under a window.
    UnderWindow,
}

/// Things that stand where they belong.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Decor {
    pub things: Vec<String>,
    pub n: (u8, u8),
    pub home: String,
    #[serde(default = "one")]
    pub p: f32,
}

/// Something that lies about in a messy room (`mess.csv`).
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Mess {
    pub item: String,
    /// Objects, one drawn for each.
    #[serde(default)]
    pub things: Vec<String>,
    /// Or clothes.
    #[serde(default)]
    pub garments: Vec<GarmentKind>,
    /// Chance that it is there in a messy room.
    pub p: f32,
    pub count: (u8, u8),
    /// Where it lies, with shares.
    pub lies: Vec<(f32, Lies)>,
    /// Share of them tipped over, or lying flat or open.
    #[serde(default)]
    pub tipped: f32,
    /// Where it belongs, with shares.
    pub homes: Vec<(f32, String)>,
    /// They lie in clusters of this many, this far apart.
    #[serde(default)]
    pub clusters: Option<((u8, u8), (f32, f32))>,
    /// Shoes: as pairs that are split, the second up to this far from the first.
    #[serde(default)]
    pub pairs: Option<f32>,
    /// Plates: the chance that one goes on a pile of its kind on a surface, and the most in a pile.
    #[serde(default)]
    pub stacks: Option<(f32, u8)>,
}

/// Where a thing lies.
#[derive(Clone, Debug, Deserialize)]
pub enum Lies {
    /// On a surface of a piece of furniture.
    On(String),
    /// On the floor, within this distance of a piece.
    Near(String, f32),
    /// On the floor, within this distance of the door.
    NearDoor(f32),
    Floor,
    /// On a rug or a mat.
    Rug,
    /// Over the back of a chair (clothes).
    ChairBack,
}

/// Where dirt collects, after about a week.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Zone {
    pub area: Area,
    /// Smallest, typical and largest, g/m².
    pub grams: (f32, f32, f32),
    /// What it is, by shares of the mass.
    pub kinds: Vec<(f32, Dirt)>,
}

#[derive(Clone, Debug, Deserialize)]
pub enum Area {
    /// All the free floor.
    OpenFloor,
    /// From the front door this far in, the door's width + 0.4 wide.
    Entry(f32),
    /// This far on the room's side of each door.
    Doorways(f32),
    /// Around and under pieces of this name, this far beyond their footprint.
    Around(String, f32),
    /// A strip this deep in front of pieces of this name.
    Front(String, f32),
    /// Beside pieces of this name, both long sides.
    Beside(String, f32),
    /// Along the walls, this deep.
    Walls(f32),
    /// Rugs.
    Rugs,
    /// Tops and shelves of furniture.
    Tops,
}

/// The room types that come with the module.
pub const ROOM_TYPES: [&str; 6] = ["living", "kitchen", "bedroom", "child", "hall", "office"];

impl Recipe {
    /// A recipe that comes with the module: one of [`ROOM_TYPES`].
    pub fn named(name: &str) -> Result<Self, String> {
        let text = match name {
            "living" => include_str!("../rooms/living.ron"),
            "kitchen" => include_str!("../rooms/kitchen.ron"),
            "bedroom" => include_str!("../rooms/bedroom.ron"),
            "child" => include_str!("../rooms/child.ron"),
            "hall" => include_str!("../rooms/hall.ron"),
            "office" => include_str!("../rooms/office.ron"),
            _ => {
                return Err(format!(
                    "no room type {name}; there are {}",
                    ROOM_TYPES.join(", ")
                ));
            }
        };
        Self::from_ron(text).map_err(|e| format!("rooms/{name}.ron: {e}"))
    }

    pub fn from_ron(text: &str) -> Result<Self, String> {
        ron::Options::default()
            .with_default_extension(ron::extensions::Extensions::IMPLICIT_SOME)
            .from_str(text)
            .map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_room_type_reads() {
        for name in ROOM_TYPES {
            assert_eq!(Recipe::named(name).unwrap().name, name);
        }
        assert!(Recipe::named("garage").is_err());
    }
}
