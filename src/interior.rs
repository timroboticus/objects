//! What a room made from a recipe holds: walls with doors and windows, furniture that opens,
//! things lying about and where each belongs, clothes and dirt.

use bevy::prelude::*;

use crate::built::Built;

/// Turns a vector of a piece's own frame (x along its width, z out of its front) into the room's.
pub fn turn(yaw: f32, v: Vec2) -> Vec2 {
    let (sin, cos) = yaw.sin_cos();
    Vec2::new(cos * v.x + sin * v.y, cos * v.y - sin * v.x)
}

/// The inverse of [`turn`].
pub fn unturn(yaw: f32, v: Vec2) -> Vec2 {
    turn(-yaw, v)
}

/// The yaw of a piece whose front looks along `front`.
pub fn yaw_of(front: Vec2) -> f32 {
    front.x.atan2(front.y)
}

/// A rectangle on the floor, turned by `yaw`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub at: Vec2,
    pub yaw: f32,
    /// Half its width and depth.
    pub half: Vec2,
}

impl Rect {
    pub fn new(at: Vec2, yaw: f32, half: Vec2) -> Self {
        Self { at, yaw, half }
    }

    pub fn corners(&self) -> [Vec2; 4] {
        [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)]
            .map(|(x, z)| self.at + turn(self.yaw, self.half * Vec2::new(x, z)))
    }

    /// In its own frame.
    pub fn local(&self, point: Vec2) -> Vec2 {
        unturn(self.yaw, point - self.at)
    }

    /// From its own frame.
    pub fn world(&self, local: Vec2) -> Vec2 {
        self.at + turn(self.yaw, local)
    }

    /// Distance from a point to the rectangle, 0 inside.
    pub fn distance(&self, point: Vec2) -> f32 {
        (self.local(point).abs() - self.half)
            .max(Vec2::ZERO)
            .length()
    }

    /// How far inside a point is: negative outside.
    pub fn depth(&self, point: Vec2) -> f32 {
        (self.half - self.local(point).abs()).min_element()
    }

    pub fn contains(&self, point: Vec2) -> bool {
        self.depth(point) >= 0.0
    }

    pub fn grown(&self, by: f32) -> Self {
        Self {
            half: self.half + by,
            ..*self
        }
    }

    pub fn area(&self) -> f32 {
        4.0 * self.half.x * self.half.y
    }

    /// Whether the two come closer than `gap`, along the directions of their sides.
    pub fn meets(&self, other: &Self, gap: f32) -> bool {
        let (a, b) = (self.corners(), other.corners());
        [self.yaw, other.yaw].iter().all(|yaw| {
            let (sin, cos) = yaw.sin_cos();
            [Vec2::new(cos, -sin), Vec2::new(sin, cos)]
                .iter()
                .all(|&axis| {
                    let range = |c: [Vec2; 4]| {
                        let along = c.map(|v| v.dot(axis));
                        let low = along.into_iter().fold(f32::INFINITY, f32::min);
                        (low, along.into_iter().fold(f32::NEG_INFINITY, f32::max))
                    };
                    let ((a0, a1), (b0, b1)) = (range(a), range(b));
                    a0 < b1 + gap && b0 < a1 + gap
                })
        })
    }

    /// A strip of `depth` in front of it (its +z side), as wide as it is.
    pub fn front(&self, depth: f32) -> Self {
        let at = self.world(Vec2::new(0.0, self.half.y + depth / 2.0));
        Self::new(at, self.yaw, Vec2::new(self.half.x, depth / 2.0))
    }

    /// Points spread over it, `step` apart, for checks by sampling.
    pub fn samples(&self, step: f32) -> Vec<Vec2> {
        let n = (2.0 * self.half / step).ceil().max(Vec2::ONE).as_uvec2();
        let mut points = Vec::new();
        for i in 0..=n.x {
            for j in 0..=n.y {
                let f = Vec2::new(i as f32 / n.x as f32, j as f32 / n.y as f32);
                points.push(self.world((f * 2.0 - 1.0) * self.half));
            }
        }
        points
    }
}

/// The part of a disc that a door sweeps: around `hinge`, from `from` turning towards `to`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sweep {
    pub hinge: Vec2,
    pub from: Vec2,
    pub to: Vec2,
    pub radius: f32,
}

impl Sweep {
    pub fn contains(&self, point: Vec2) -> bool {
        let v = point - self.hinge;
        v.length() <= self.radius && v.dot(self.from) >= -1e-4 && v.dot(self.to) >= -1e-4
    }

    pub fn samples(&self) -> Vec<Vec2> {
        let mut points = vec![self.hinge];
        let steps = ((self.radius / 0.05).ceil() as usize).max(2);
        for i in 1..=steps {
            let r = self.radius * i as f32 / steps as f32;
            for k in 0..=12 {
                let a = k as f32 / 12.0 * std::f32::consts::FRAC_PI_2;
                points.push(self.hinge + (self.from * a.cos() + self.to * a.sin()) * r);
            }
        }
        points
    }

    pub fn meets(&self, rect: &Rect) -> bool {
        self.samples().iter().any(|&p| rect.contains(p))
            || rect.samples(0.05).iter().any(|&p| self.contains(p))
    }

    pub fn meets_sweep(&self, other: &Sweep) -> bool {
        self.samples().iter().any(|&p| other.contains(p))
            || other.samples().iter().any(|&p| self.contains(p))
    }
}

/// The floor: a rectangle around the origin, perhaps without one corner (an L).
#[derive(Clone, Debug, PartialEq)]
pub struct Floor {
    /// Along x and z.
    pub size: Vec2,
    /// The corner taken away: its signs, and its size.
    pub cut: Option<(Vec2, Vec2)>,
}

impl Floor {
    fn cut_rect(&self) -> Option<Rect> {
        self.cut.map(|(corner, size)| {
            let at = corner * (self.size - size) / 2.0;
            Rect::new(at, 0.0, size / 2.0)
        })
    }

    /// Whether a circle of `radius` fits on the floor there.
    pub fn holds(&self, point: Vec2, radius: f32) -> bool {
        let inside = (self.size / 2.0 - point.abs()).min_element() >= radius;
        let off_cut = |c: Rect| {
            if c.contains(point) {
                -c.depth(point) >= radius
            } else {
                c.distance(point) >= radius
            }
        };
        inside && self.cut_rect().is_none_or(off_cut)
    }

    pub fn area(&self) -> f32 {
        self.size.x * self.size.y - self.cut.map_or(0.0, |(_, s)| s.x * s.y)
    }

    /// Corners, counter-clockwise seen from above (+y), so that the room is to the left of each wall.
    pub fn corners(&self) -> Vec<Vec2> {
        let h = self.size / 2.0;
        let square = [
            Vec2::new(-h.x, -h.y),
            Vec2::new(-h.x, h.y),
            Vec2::new(h.x, h.y),
            Vec2::new(h.x, -h.y),
        ];
        let Some((corner, size)) = self.cut else {
            return square.to_vec();
        };
        let mut corners = Vec::new();
        for c in square {
            if c.signum() == corner {
                // Go round the missing corner.
                let along_x = Vec2::new(c.x - corner.x * size.x, c.y);
                let inner = c - corner * size;
                let along_z = Vec2::new(c.x, c.y - corner.y * size.y);
                let before = corners.last().copied().unwrap_or(square[3]);
                if (before.x - c.x).abs() < 1e-6 {
                    corners.extend([along_z, inner, along_x]);
                } else {
                    corners.extend([along_x, inner, along_z]);
                }
            } else {
                corners.push(c);
            }
        }
        corners
    }

    /// The walls, each from one corner to the next.
    pub fn walls(&self) -> Vec<Wall> {
        let corners = self.corners();
        (0..corners.len())
            .map(|i| Wall {
                from: corners[i],
                to: corners[(i + 1) % corners.len()],
            })
            .collect()
    }

    /// Shortest distance to a wall.
    pub fn to_wall(&self, point: Vec2) -> f32 {
        self.walls()
            .iter()
            .map(|w| w.distance(point))
            .fold(f32::INFINITY, f32::min)
    }

    /// The short and long side of the rectangle around it.
    pub fn sides(&self) -> (f32, f32) {
        (self.size.min_element(), self.size.max_element())
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wall {
    pub from: Vec2,
    pub to: Vec2,
}

impl Wall {
    pub fn length(&self) -> f32 {
        self.from.distance(self.to)
    }

    pub fn along(&self) -> Vec2 {
        (self.to - self.from).normalize()
    }

    /// Into the room.
    pub fn inward(&self) -> Vec2 {
        let a = self.along();
        Vec2::new(a.y, -a.x)
    }

    /// The point `s` along it.
    pub fn at(&self, s: f32) -> Vec2 {
        self.from + self.along() * s
    }

    pub fn distance(&self, point: Vec2) -> f32 {
        let s = (point - self.from)
            .dot(self.along())
            .clamp(0.0, self.length());
        self.at(s).distance(point)
    }
}

/// A door in a wall. Doors of the room swing into it; those that lead to a hall's other rooms,
/// and an outward front door, swing away from it.
#[derive(Clone, Debug, PartialEq)]
pub struct Door {
    pub wall: usize,
    /// Middle of the opening, from the wall's start.
    pub along_m: f32,
    /// Of the opening in the frame.
    pub width_m: f32,
    pub height_m: f32,
    /// None for a doorless opening.
    pub leaf: Option<Leaf>,
    pub front: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Leaf {
    pub width_m: f32,
    pub thickness_m: f32,
    pub mass_kg: f32,
    /// Toward the wall's end (+1) or its start (−1), seen from the hinge.
    pub latch_side: f32,
    pub into_room: bool,
    /// How far it opens before it meets the wall or its stop.
    pub open_rad: f32,
    /// At spawn.
    pub start_rad: f32,
    pub handle_height_m: f32,
    /// Force at the handle to open it once unlatched.
    pub force_n: f32,
    pub closes_by_itself: bool,
    /// Dry friction torque of its hinges.
    pub friction_nm: f32,
}

impl Door {
    /// Hinge point on the floor, at the room's face of the wall.
    pub fn hinge(&self, walls: &[Wall]) -> Option<Vec2> {
        let leaf = self.leaf.as_ref()?;
        let wall = &walls[self.wall];
        Some(wall.at(self.along_m - leaf.latch_side * self.width_m / 2.0))
    }

    pub fn middle(&self, walls: &[Wall]) -> Vec2 {
        walls[self.wall].at(self.along_m)
    }

    /// The floor that its leaf sweeps inside the room, if it opens into it.
    pub fn sweep(&self, walls: &[Wall]) -> Option<Sweep> {
        let leaf = self.leaf.as_ref().filter(|l| l.into_room)?;
        let wall = &walls[self.wall];
        Some(Sweep {
            hinge: self.hinge(walls)?,
            from: wall.along() * leaf.latch_side,
            to: wall.inward(),
            radius: leaf.width_m + 0.05,
        })
    }

    /// The free floor that rule D4 wants in front of it.
    pub fn front(&self, walls: &[Wall]) -> Rect {
        let wall = &walls[self.wall];
        let at = self.middle(walls) + wall.inward() * 0.45;
        Rect::new(
            at,
            yaw_of(wall.inward()),
            Vec2::new((self.width_m + 0.3) / 2.0, 0.45),
        )
    }

    /// Clear width of the opening.
    pub fn clear_m(&self) -> f32 {
        match &self.leaf {
            Some(leaf) => self.width_m - leaf.thickness_m - 0.06,
            None => self.width_m,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Window {
    pub wall: usize,
    pub along_m: f32,
    pub width_m: f32,
    pub sill_m: f32,
    pub head_m: f32,
}

impl Window {
    /// The floor in front of it where nothing may stand higher than the sill (rule G5).
    pub fn front(&self, walls: &[Wall]) -> Rect {
        let wall = &walls[self.wall];
        let at = wall.at(self.along_m) + wall.inward() * 0.3;
        Rect::new(
            at,
            yaw_of(wall.inward()),
            Vec2::new(self.width_m / 2.0, 0.3),
        )
    }
}

/// Where a thing or a speck of dirt lies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Support {
    Floor,
    /// On a rug, by its index.
    Rug(usize),
    /// On top of or in a piece of furniture, by its index, on its surface of this index.
    Furniture(usize, usize),
}

/// A flat place on a piece of furniture where things can lie, in the piece's frame.
#[derive(Clone, Debug, PartialEq)]
pub struct Surface {
    pub name: String,
    /// Middle, on the surface.
    pub at: Vec3,
    /// Half its width and depth.
    pub half: Vec2,
    /// Space above it, up to what covers it (another shelf or the ceiling).
    pub clear_m: f32,
    /// Behind a door or in a drawer, which is its index in the piece's moving parts.
    pub behind: Option<usize>,
}

/// A piece of furniture: downloaded, or built of panels with real hinges and runners.
#[derive(Clone, Debug)]
pub struct Furniture {
    /// What the recipe calls it, such as `sofa` or `wardrobe`.
    pub name: String,
    /// What a detector trained on COCO would call it, or our own name.
    pub class: String,
    pub look: Look,
    /// Its footprint; its front is its +z side.
    pub rect: Rect,
    /// Lowest point of its footprint above the floor, such as a TV on its bench.
    pub base_m: f32,
    pub height_m: f32,
    /// Free height under it, for a vacuum (C15). 0 if it stands on the floor all over.
    pub under_m: f32,
    pub surfaces: Vec<Surface>,
    /// Can be pushed: chairs.
    pub loose: bool,
    /// How far it stands from the wall behind it, if any.
    pub wall_gap_m: Option<f32>,
    /// The piece it was placed by, such as the bed of a nightstand.
    pub partner: Option<usize>,
}

#[derive(Clone, Debug)]
pub enum Look {
    /// In [`crate::Objects::all`].
    Object(usize),
    Built(Box<Built>),
    /// Flat on the floor: a rug or doormat.
    Mat {
        color: Color,
        thickness_m: f32,
    },
}

impl Furniture {
    /// Footprints of its panels that stand on the floor, such as a table's legs.
    pub fn feet(&self) -> Vec<Rect> {
        let Some(built) = self.built() else {
            return Vec::new();
        };
        let low = built
            .panels
            .iter()
            .filter(|p| p.center.y - p.size.y / 2.0 < 0.01);
        low.map(|p| {
            Rect::new(
                self.rect.world(p.center.xz()),
                self.rect.yaw,
                p.size.xz() / 2.0,
            )
        })
        .collect()
    }

    pub fn built(&self) -> Option<&Built> {
        match &self.look {
            Look::Built(built) => Some(built),
            _ => None,
        }
    }

    pub fn is_mat(&self) -> bool {
        matches!(self.look, Look::Mat { .. })
    }

    /// A surface in room coordinates: middle, half size and yaw.
    pub fn surface(&self, index: usize) -> (Vec3, Vec2, f32) {
        let s = &self.surfaces[index];
        let at = self.rect.world(s.at.xz());
        (
            Vec3::new(at.x, self.base_m + s.at.y, at.y),
            s.half,
            self.rect.yaw,
        )
    }
}

/// Where things belong when the room is tidy.
#[derive(Clone, Debug, PartialEq)]
pub struct Home {
    /// Such as `bookshelf`, `sink`, `toy box` or `to the kitchen`.
    pub name: String,
    /// The furniture that it is in or on, and its surface there.
    pub on: Option<(usize, usize)>,
    /// Middle of its opening, and the opening's half width and depth, in the room.
    pub at: Vec3,
    pub half: Vec2,
    pub yaw: f32,
    /// Of a container: its inner volume.
    pub volume_m3: Option<f32>,
    /// Its opening is within the robot's reach band (rule R1); nothing is sent to it otherwise.
    pub reachable: bool,
}

impl Home {
    /// Whether a thing of this size goes through its opening. A long thing stands in a container,
    /// such as an umbrella in its stand; what goes to the kitchen is put down beside the tray.
    pub fn takes(&self, size: Vec3) -> bool {
        let mut sides = size.to_array();
        sides.sort_by(f32::total_cmp);
        let across = if self.volume_m3.is_some() {
            sides[1]
        } else {
            sides[2]
        };
        self.name == "to the kitchen" || across < 2.0 * self.half.length() - 0.02
    }
}

/// How a thing lies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lying {
    Upright,
    Tipped,
    Flat,
}

/// Something small that lies about, or stands where it belongs.
#[derive(Clone, Debug)]
pub struct Thing {
    /// In [`crate::Objects::all`].
    pub object: usize,
    /// What the recipe calls it, such as `cup or mug`.
    pub item: String,
    pub pose: Transform,
    pub on: Support,
    pub lying: Lying,
    /// Its footprint.
    pub rect: Rect,
    /// In [`Interior::homes`].
    pub belongs: usize,
    /// Out of place, for the robot to tidy up.
    pub mess: bool,
    /// In [`Interior::things`]: the one it lies on, in a pile.
    pub stacked_on: Option<usize>,
}

impl Interior {
    /// The bottom of the pile that a thing is in, or the thing itself.
    pub fn pile_of(&self, mut thing: usize) -> usize {
        while let Some(below) = self.things[thing].stacked_on {
            thing = below;
        }
        thing
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
pub enum GarmentKind {
    Shirt,
    Trousers,
    Sock,
    Jacket,
    Scarf,
    /// A bath towel.
    Towel,
    DishTowel,
    Blanket,
}

impl GarmentKind {
    /// Its class, such as `shirt`.
    pub fn class(self) -> &'static str {
        match self {
            Self::Shirt => "shirt",
            Self::Trousers => "trousers",
            Self::Sock => "sock",
            Self::Jacket => "jacket",
            Self::Scarf => "scarf",
            Self::Towel | Self::DishTowel => "towel",
            Self::Blanket => "blanket",
        }
    }
}

/// How cloth lies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Draped {
    Crumpled,
    OverChairBack,
    Folded,
    Hung,
    Flat,
}

/// A piece of cloth, for the engine's cloth to spawn.
#[derive(Clone, Debug)]
pub struct Garment {
    pub kind: GarmentKind,
    /// The mess item it is, such as `socks`.
    pub item: String,
    /// Middle of the bottom of the heap, or of the bar it hangs over.
    pub at: Vec3,
    pub yaw: f32,
    pub on: Support,
    pub how: Draped,
    /// Its footprint.
    pub rect: Rect,
    pub mass_kg: f32,
    pub belongs: usize,
    pub mess: bool,
}

/// Kinds of dirt: the engine's `DirtKind::presets`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Deserialize)]
pub enum Dirt {
    Sand,
    Crumb,
    Dust,
    Hair,
    Fluff,
}

impl Dirt {
    pub const ALL: [Dirt; 5] = [Dirt::Sand, Dirt::Crumb, Dirt::Dust, Dirt::Hair, Dirt::Fluff];

    /// Mass of one speck in the engine.
    pub fn speck_kg(self) -> f32 {
        match self {
            Dirt::Sand => 3.7e-8,
            Dirt::Crumb => 1.0e-6,
            Dirt::Dust => 1.0e-6,
            Dirt::Hair => 3e-7,
            Dirt::Fluff => 5e-6,
        }
    }

    /// Its name in the engine.
    pub fn name(self) -> &'static str {
        match self {
            Dirt::Sand => "sand",
            Dirt::Crumb => "crumb",
            Dirt::Dust => "dust",
            Dirt::Hair => "hair",
            Dirt::Fluff => "fluff",
        }
    }
}

/// Specks of one kind for the engine to drop at random places in a small square
/// (`engine::prelude::Dirt::scatter`). There are fewer than the mass would make when a room has
/// more than `FurnishConfig::dirt_specks`: then each stands for `kg / count` of it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Scatter {
    pub kind: Dirt,
    pub count: u32,
    /// Corners (x, z).
    pub low: Vec2,
    pub high: Vec2,
    /// Height of what they fall on.
    pub height_m: f32,
    pub on: Support,
    /// The mass that they stand for.
    pub kg: f32,
    /// In [`Interior::dirt_zones`].
    pub zone: usize,
}

/// Where the recipe put dirt, and how much.
#[derive(Clone, Debug, PartialEq)]
pub struct DirtZone {
    pub name: String,
    pub area: Rect,
    pub on: Support,
    /// Height of the surface.
    pub height_m: f32,
    pub grams_per_m2: f32,
    /// Range the recipe allows (rule M8).
    pub allowed: (f32, f32),
    /// Only part of the rectangle counts, such as the floor around a table but not under a
    /// cupboard: its area in m².
    pub area_m2: f32,
}

/// What the robot is like, for the checks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reach {
    pub radius_m: f32,
    /// From the edge of its body.
    pub reach_m: f32,
    /// Heights where it can put things and use handles.
    pub band_m: (f32, f32),
    /// The largest push or pull at a handle.
    pub push_n: f32,
    /// Height of its vacuum's head, for dirt under furniture.
    pub vacuum_m: f32,
}

/// A room made from a recipe. The engine-facing parts are plain data.
#[derive(Clone, Debug)]
pub struct Interior {
    /// The recipe's name, such as `living`.
    pub kind: String,
    /// See [`crate::FurnishConfig::free_storage`].
    pub free_storage: bool,
    /// 0 tidy, 1 lived-in, 2 messy, 3 very messy.
    pub mess: u8,
    pub floor: Floor,
    pub walls: Vec<Wall>,
    pub ceiling_m: f32,
    pub doors: Vec<Door>,
    pub windows: Vec<Window>,
    /// The stretch of wall and the floor before it that [`crate::FurnishConfig::wall_space`] asked to keep
    /// free: its back along the wall.
    pub wall_space: Option<Rect>,
    /// Footprint, bottom and top.
    pub radiators: Vec<(Rect, f32, f32)>,
    pub furniture: Vec<Furniture>,
    pub things: Vec<Thing>,
    pub garments: Vec<Garment>,
    pub homes: Vec<Home>,
    pub dirt: Vec<Scatter>,
    pub dirt_zones: Vec<DirtZone>,
    pub reach: Reach,
    /// Moving parts of furniture and room doors that are open at the start.
    pub open: Vec<Opened>,
    /// Kept for the checks: how many tries it took.
    pub tries: usize,
    pub recipe: std::sync::Arc<crate::recipe::Recipe>,
}

/// A door, drawer or lid that is not closed.
#[derive(Clone, Debug, PartialEq)]
pub struct Opened {
    /// A furniture's index and its moving part's, or a room door's index with `None`.
    pub furniture: Option<usize>,
    pub part: usize,
    /// Angle or travel.
    pub by: f32,
}

impl Interior {
    /// Whether a robot of this radius can stand there: on the floor and clear of furniture,
    /// radiators and things on the floor. Rugs, mats and clothes, which it can step on, don't
    /// count.
    pub fn is_free(&self, point: Vec2, radius_m: f32) -> bool {
        self.floor.holds(point, radius_m) && self.clear_of_furniture(point, radius_m) && {
            let on_floor = self
                .things
                .iter()
                .filter(|t| matches!(t.on, Support::Floor | Support::Rug(_)));
            on_floor
                .map(|t| &t.rect)
                .all(|r| r.distance(point) > radius_m)
        }
    }

    /// Whether a circle of `radius_m` there keeps clear of the leaves of the doors that open into
    /// the room, as they stand at the start.
    pub fn clear_of_leaves(&self, point: Vec2, radius_m: f32) -> bool {
        self.doors.iter().enumerate().all(|(d, door)| {
            let (Some(leaf), Some(sweep)) = (&door.leaf, door.sweep(&self.walls)) else {
                return true;
            };
            let open = self
                .open
                .iter()
                .find(|o| o.furniture.is_none() && o.part == d);
            let by = open.map_or(leaf.start_rad, |o| o.by);
            let reach = sweep.from * by.cos() + sweep.to * by.sin();
            // Its pivot stands off the wall by about its thickness.
            let from = sweep.hinge + sweep.to * leaf.thickness_m;
            let along = (point - from).dot(reach).clamp(0.0, leaf.width_m);
            let nearest = from + reach * along;
            nearest.distance(point) > radius_m + leaf.thickness_m
        })
    }

    /// Like [`Interior::is_free`], without things and clothes.
    pub fn clear_of_furniture(&self, point: Vec2, radius_m: f32) -> bool {
        let standing = self
            .furniture
            .iter()
            .filter(|f| !f.is_mat() && f.base_m < 0.5);
        standing
            .map(|f| &f.rect)
            .all(|r| r.distance(point) > radius_m)
            && self
                .radiators
                .iter()
                .all(|(r, _, _)| r.distance(point) > radius_m)
            && self
                .opened_fronts()
                .iter()
                .all(|r| r.distance(point) > radius_m)
    }

    /// Footprints of open doors and drawers of furniture.
    pub fn opened_fronts(&self) -> Vec<Rect> {
        let mut fronts = Vec::new();
        for open in &self.open {
            let Some(f) = open.furniture else { continue };
            let piece = &self.furniture[f];
            if let Some(built) = piece.built() {
                fronts.extend(built.moving[open.part].footprint(open.by, &piece.rect));
            }
        }
        fronts
    }

    /// The width and depth of the rectangle around the floor.
    pub fn size(&self) -> Vec2 {
        self.floor.size
    }

    /// Loose things and clothes that are out of place.
    pub fn mess_count(&self) -> usize {
        self.things.iter().filter(|t| t.mess).count()
            + self.garments.iter().filter(|g| g.mess).count()
    }
}
