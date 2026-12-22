//! Rooms made from recipes: [`RoomLayout::furnish`].

use std::collections::VecDeque;
use std::f32::consts::{FRAC_PI_2, PI, TAU};
use std::sync::Arc;

use bevy::prelude::*;
use engine::prelude::{Lighting, LightingConfig, LightingKind};
use rand::seq::IndexedRandom;
use rand::{Rng, SeedableRng};
use rand_chacha::ChaCha8Rng;

use crate::built::{self, Built, Cabinet, Fittings, Motion, Row, Stuff};
use crate::interior::*;
use crate::interior::{Rect, Window};
use crate::load::Objects;
const DIRT_CELL_M: f32 = 0.1;

use crate::recipe::{Area, Item, Lies, Make, Mess, Recipe, Spot};
use crate::room::{Piece, RoomLayout};
use crate::rules;
use crate::variety::Variation;

/// What a room made from a recipe must suit.
#[derive(Clone, Debug)]
pub struct FurnishConfig {
    /// Space that the robot needs around its center.
    pub robot_radius_m: f32,
    /// How far the robot reaches beyond the edge of its body.
    pub reach_m: f32,
    /// Heights where the robot can put things and use handles.
    pub reach_band_m: (f32, f32),
    /// The largest force that the robot can push or pull with at a handle.
    pub push_n: f32,
    /// Height of the robot's vacuum head.
    pub vacuum_m: f32,
    /// 0 tidy, 1 lived-in, 2 messy, 3 very messy. Drawn if `None`.
    pub mess: Option<u8>,
    /// Most specks of dirt; each stands for more mass if there would be more.
    pub dirt_specks: u32,
    /// Most clothes, which are cloth. At rest they cost nothing; each that moves costs about
    /// 0.35 s of processor time per simulated second, and laying each down about 0.6 s once.
    pub garments: usize,
    /// Class of an object that has to be in the room. Its first one is `RoomLayout::target`.
    pub target: Option<String>,
    pub lighting: LightingConfig,
    /// Rooms to try before giving up.
    pub tries: usize,
    /// Low storage with drawers or doors (bedside tables, TV benches, pedestals) stands free
    /// instead of fixed (the default).
    pub free_storage: bool,
    /// Width along a wall and depth into the room to keep free of furniture and of things on the
    /// floor, such as for a bench of tools and the robot before it. See `Interior::wall_space`.
    pub wall_space: Option<Vec2>,
    /// Objects differ from room to room. The originals if `None`.
    pub variation: Option<Variation>,
}

impl Default for FurnishConfig {
    fn default() -> Self {
        Self {
            robot_radius_m: 0.2,
            reach_m: 0.3,
            reach_band_m: (0.12, 0.9),
            push_n: 22.0,
            vacuum_m: 0.08,
            mess: None,
            dirt_specks: 100_000,
            garments: 8,
            target: None,
            lighting: LightingConfig {
                margin_m: 0.0,
                ..default()
            },
            tries: 600,
            free_storage: true,
            wall_space: None,
            variation: None,
        }
    }
}

impl FurnishConfig {
    pub fn reach(&self) -> Reach {
        Reach {
            radius_m: self.robot_radius_m,
            reach_m: self.reach_m,
            band_m: self.reach_band_m,
            push_n: self.push_n,
            vacuum_m: self.vacuum_m,
        }
    }
}

impl RoomLayout {
    /// A room of the recipe's type with doors, windows, furniture that opens, things lying about
    /// and where each belongs, and dirt. Tries rooms until one passes every rule that must hold
    /// and at most two of those that should ([`crate::check`]).
    pub fn furnish(
        seed: u64,
        recipe: &Recipe,
        config: &FurnishConfig,
        objects: &Objects,
    ) -> Result<Self, String> {
        check_objects(recipe, objects)?;
        let variety = config.variation.map(|v| Arc::new(objects.varied(seed, &v)));
        let objects = variety.as_deref().unwrap_or(objects);
        let mut rng = ChaCha8Rng::seed_from_u64(seed);
        let mut why: std::collections::BTreeMap<String, u32> = Default::default();
        for tries in 1..=config.tries {
            let mut make = Maker::new(&mut rng, recipe, config, objects);
            let Some(mut interior) = make.room() else {
                *why.entry(make.why).or_default() += 1;
                continue;
            };
            interior.tries = tries;
            let Some(layout) = layout(&mut rng, interior, config, objects) else {
                *why.entry("no place for the robot to start".into())
                    .or_default() += 1;
                continue;
            };
            let found = rules::check(&layout, objects);
            let must = found.iter().filter(|v| v.must).count();
            let should = found.len() - must;
            let mut layout = layout;
            if must == 0 && should <= 2 {
                if !solids_apart(&mut layout, objects) {
                    *why.entry("solids inside each other".into()).or_default() += 1;
                    continue;
                }
                return Ok(layout.with_variety(variety));
            }
            let broken = found.iter().filter(|v| v.must || must == 0);
            for v in broken {
                *why.entry(format!("{} broken", v.rule)).or_default() += 1;
            }
        }
        let mut why: Vec<_> = why.into_iter().collect();
        why.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
        let why: Vec<String> = why
            .iter()
            .take(4)
            .map(|(w, n)| format!("{w} ({n})"))
            .collect();
        Err(format!(
            "found no {} room that passes the rules in {} tries; most often: {}",
            recipe.name,
            config.tries,
            why.join(", ")
        ))
    }
}

/// Deeper than this, two solids of a room start inside each other.
const INSIDE_M: f64 = 0.0005;
/// Most that a thing is lifted out of what it lies on.
const LIFT_M: f32 = 0.04;

/// Whether the solids of a room start clear of each other, as the physics engine finds their
/// collision shapes. Furnishing works with footprints and the heights of surfaces, which are only
/// near them: a thing on a sofa's seat, a shelf or a rug may start in it. Such things are lifted
/// out, with what lies on them; one that is still in something when lifted 4 cm, such as one in
/// the side of a bookcase, throws the room away.
fn solids_apart(layout: &mut RoomLayout, objects: &Objects) -> bool {
    let mut lifted = Vec::new();
    loop {
        let mut world = World::new();
        let mut queue = bevy::ecs::world::CommandQueue::default();
        let floor = engine::prelude::MaterialSpec::default();
        layout.spawn(&mut Commands::new(&mut queue, &world), objects, &floor);
        queue.apply(&mut world);
        let found = engine::prelude::start_penetrations(&mut world, INSIDE_M);
        if found.is_empty() {
            return true;
        }
        let Some(interior) = layout.interior.as_mut() else {
            return false;
        };
        lifted.resize(interior.things.len(), 0.0);
        let mut lift = vec![0.0f32; interior.things.len()];
        for (a, b, depth) in &found {
            let things = &interior.things;
            let upper = match (thing_named(a), thing_named(b)) {
                (Some(x), Some(y))
                    if things[x].pose.translation.y < things[y].pose.translation.y =>
                {
                    y
                }
                (Some(x), _) | (None, Some(x)) => x,
                (None, None) => return false,
            };
            lift[upper] = lift[upper].max(*depth as f32 + INSIDE_M as f32);
        }
        for t in 0..lift.len() {
            let up: f32 = (0..lift.len())
                .filter(|&below| on_pile_above(interior, t, below))
                .map(|below| lift[below])
                .sum();
            interior.things[t].pose.translation.y += up;
            lifted[t] += up;
            if lifted[t] > LIFT_M {
                return false;
            }
        }
    }
}

/// Whether thing `t` is `below` or lies on it, in a pile.
fn on_pile_above(interior: &Interior, mut t: usize, below: usize) -> bool {
    loop {
        if t == below {
            return true;
        }
        match interior.things[t].stacked_on {
            Some(next) => t = next,
            None => return false,
        }
    }
}

/// The thing that a geom of a spawned room belongs to, by the name that `spawn` gives it.
fn thing_named(geom: &str) -> Option<usize> {
    let body = geom.split('/').nth(1)?;
    body.rsplit_once(" thing ")?.1.parse().ok()
}

fn check_objects(recipe: &Recipe, objects: &Objects) -> Result<(), String> {
    let mut wanted: Vec<&String> = Vec::new();
    for item in &recipe.furniture {
        for (_, look) in &item.looks {
            if let Make::Object(ids) = look {
                wanted.extend(ids);
            }
        }
    }
    for mess in &recipe.mess {
        wanted.extend(&mess.things);
    }
    for decor in &recipe.decor {
        wanted.extend(&decor.things);
    }
    let mut missing: Vec<&str> = wanted
        .into_iter()
        .filter(|id| objects.find(id).is_none())
        .map(String::as_str)
        .collect();
    missing.dedup();
    if missing.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "the objects folder lacks {}: run `go-task objects:get` again",
            missing.join(", ")
        ))
    }
}

/// Uniform, or from a triangle around a typical value.
pub fn triangle(rng: &mut ChaCha8Rng, (low, typical, high): (f32, f32, f32)) -> f32 {
    if high <= low {
        return low;
    }
    let u: f32 = rng.random();
    let split = (typical - low) / (high - low);
    if u < split {
        low + ((high - low) * (typical - low) * u).sqrt()
    } else {
        high - ((high - low) * (high - typical) * (1.0 - u)).sqrt()
    }
}

pub fn between(rng: &mut ChaCha8Rng, (low, high): (f32, f32)) -> f32 {
    if high > low {
        rng.random_range(low..high)
    } else {
        low
    }
}

fn count(rng: &mut ChaCha8Rng, (low, high): (u8, u8)) -> usize {
    rng.random_range(low..=high.max(low)) as usize
}

fn weighted<'a, T>(rng: &mut ChaCha8Rng, choices: &'a [(f32, T)]) -> &'a T {
    let total: f32 = choices.iter().map(|c| c.0).sum();
    let mut u = rng.random::<f32>() * total;
    for (w, c) in choices {
        if u < *w {
            return c;
        }
        u -= w;
    }
    &choices.last().expect("not empty").1
}

/// Floor that furniture must leave free.
#[derive(Clone, Debug)]
enum Keep {
    Rect(Rect),
    Sweep(Sweep),
    /// Free up to this height: a piece on legs may stand over it.
    Below(Rect, f32),
}

impl Keep {
    fn meets(&self, rect: &Rect) -> bool {
        match self {
            Keep::Rect(r) | Keep::Below(r, _) => r.meets(rect, 0.0),
            Keep::Sweep(s) => s.meets(rect),
        }
    }
}

/// Where the robot can stand, reached from a door.
pub struct Reached {
    pub points: Vec<Vec2>,
    low: Vec2,
    size: IVec2,
    seen: Vec<bool>,
}

impl Reached {
    /// Places 0.05 m apart that a robot reaches from `from` through places where `free` holds.
    pub fn new(interior: &Interior, from: &[Vec2], free: impl Fn(Vec2) -> bool) -> Self {
        let cell_m = 0.05;
        let size_m = interior.floor.size;
        let low = -size_m / 2.0;
        let size = (size_m / cell_m).ceil().as_ivec2() + 1;
        let point = |c: IVec2| low + c.as_vec2() * cell_m;
        let n = (size.x * size.y) as usize;
        let mut seen = vec![false; n];
        let mut points = Vec::new();
        let mut todo = VecDeque::new();
        for start in from {
            todo.push_back(((*start - low) / cell_m).round().as_ivec2());
        }
        while let Some(c) = todo.pop_front() {
            if c.x < 0 || c.y < 0 || c.x >= size.x || c.y >= size.y {
                continue;
            }
            let i = (c.y * size.x + c.x) as usize;
            if std::mem::replace(&mut seen[i], true) || !free(point(c)) {
                continue;
            }
            points.push(point(c));
            for d in [IVec2::X, IVec2::NEG_X, IVec2::Y, IVec2::NEG_Y] {
                todo.push_back(c + d);
            }
        }
        let mut reached = vec![false; n];
        for p in &points {
            let c = ((*p - low) / cell_m).round().as_ivec2();
            reached[(c.y * size.x + c.x) as usize] = true;
        }
        Self {
            points,
            low,
            size,
            seen: reached,
        }
    }

    /// Whether every place reached here is reached in `other` too, except those for which
    /// `except` holds.
    fn kept_in(&self, other: &Reached, except: impl Fn(Vec2) -> bool) -> bool {
        self.points.iter().all(|&p| {
            let c = ((p - other.low) / 0.05).round().as_ivec2();
            let inside = c.x >= 0 && c.y >= 0 && c.x < other.size.x && c.y < other.size.y;
            except(p) || (inside && other.seen[(c.y * other.size.x + c.x) as usize])
        })
    }

    /// Whether a reached place is within `distance` of what `far` measures.
    pub fn near(&self, distance: f32, far: impl Fn(Vec2) -> f32) -> bool {
        self.points.iter().any(|&p| far(p) <= distance)
    }
}

/// Points just inside the room in front of a door, from where the robot comes in.
pub fn door_steps(room: &Interior, door: &Door, radius: f32) -> Vec<Vec2> {
    let wall = &room.walls[door.wall];
    let middle = door.middle(&room.walls);
    (0..16)
        .map(|i| middle + wall.inward() * (radius + 0.02 + i as f32 * 0.05))
        .collect()
}

/// A room being made.
struct Maker<'a> {
    rng: &'a mut ChaCha8Rng,
    recipe: &'a Recipe,
    config: &'a FurnishConfig,
    objects: &'a Objects,
    room: Interior,
    /// With the piece that they belong to, which may stand in them.
    keep: Vec<(Keep, Option<usize>)>,
    /// Recipe items already decided, as the mate of another.
    decided: Vec<usize>,
    /// Recipe items already chosen, such as the table of an eat-in kitchen.
    chosen: Vec<usize>,
    /// The piece that each piece was placed with, such as the table of a chair.
    group: Vec<Option<usize>>,
    /// The recipe item of each piece.
    items: Vec<Option<usize>>,
    why: String,
    reached: Option<Reached>,
}

impl<'a> Maker<'a> {
    fn new(
        rng: &'a mut ChaCha8Rng,
        recipe: &'a Recipe,
        config: &'a FurnishConfig,
        objects: &'a Objects,
    ) -> Self {
        let mess = config
            .mess
            .unwrap_or_else(|| *weighted(rng, &[(0.15, 0u8), (0.4, 1), (0.4, 2), (0.05, 3)]));
        let room = Interior {
            kind: recipe.name.clone(),
            mess,
            floor: Floor {
                size: Vec2::ONE,
                cut: None,
            },
            walls: Vec::new(),
            ceiling_m: 2.5,
            doors: Vec::new(),
            windows: Vec::new(),
            wall_space: None,
            radiators: Vec::new(),
            furniture: Vec::new(),
            things: Vec::new(),
            garments: Vec::new(),
            homes: Vec::new(),
            dirt: Vec::new(),
            dirt_zones: Vec::new(),
            reach: config.reach(),
            free_storage: config.free_storage,
            open: Vec::new(),
            tries: 0,
            recipe: Arc::new(recipe.clone()),
        };
        Self {
            rng,
            recipe,
            config,
            objects,
            room,
            keep: Vec::new(),
            decided: Vec::new(),
            chosen: Vec::new(),
            group: Vec::new(),
            items: Vec::new(),
            why: String::new(),
            reached: None,
        }
    }

    fn fail<T>(&mut self, why: impl Into<String>) -> Option<T> {
        self.why = why.into();
        None
    }

    fn room(&mut self) -> Option<Interior> {
        // A kitchen with a table is an eat-in kitchen: larger, with its counters on one or two
        // walls.
        let table = self
            .recipe
            .furniture
            .iter()
            .position(|i| i.name == "kitchen table");
        if let (Some(_), Some(t)) = (&self.recipe.kitchen, table) {
            let p = self.recipe.furniture[t].p.clamp(0.0, 1.0);
            if self.rng.random_bool(f64::from(p)) {
                self.chosen.push(t);
            } else {
                self.decided.push(t);
            }
        }
        self.shape()?;
        self.ceiling();
        self.doors()?;
        self.windows()?;
        self.wall_space()?;
        if let Some(kitchen) = self.recipe.kitchen.clone() {
            self.kitchen(&kitchen)?;
        }
        for i in 0..self.recipe.furniture.len() {
            self.item(i)?;
        }
        self.homes();
        self.furniture_state();
        let radius = self.config.robot_radius_m;
        let steps = door_steps(&self.room, &self.room.doors[0], radius);
        let room = &self.room;
        self.reached = Some(Reached::new(room, &steps, |p| {
            room.floor.holds(p, radius) && room.clear_of_furniture(p, radius)
        }));
        self.decor()?;
        self.mess()?;
        self.dirt();
        Some(self.room.clone())
    }

    fn shape(&mut self) -> Option<()> {
        let r = self.recipe;
        for _ in 0..200 {
            let area = if self.chosen.is_empty() {
                triangle(self.rng, r.area_m2)
            } else {
                between(self.rng, (r.area_m2.1, r.area_m2.2))
            };
            let aspect = between(self.rng, r.aspect);
            let l = self.rng.random_bool(f64::from(r.l_shape.clamp(0.0, 1.0)));
            let cut = l.then(|| {
                Vec2::new(
                    self.rng.random_range(0.25..0.45),
                    self.rng.random_range(0.25..0.45),
                )
            });
            let full = area / (1.0 - cut.map_or(0.0, |c| c.x * c.y));
            let short = (full / aspect).sqrt();
            let long = short * aspect;
            let inside = |v: f32, (a, b): (f32, f32)| v >= a && v <= b;
            if !inside(short, r.short_m) || !inside(long, r.long_m) {
                continue;
            }
            let size = if self.rng.random_bool(0.5) {
                Vec2::new(short, long)
            } else {
                Vec2::new(long, short)
            };
            let sign = |rng: &mut ChaCha8Rng| if rng.random_bool(0.5) { 1.0 } else { -1.0 };
            let cut = cut.map(|c| (Vec2::new(sign(self.rng), sign(self.rng)), c * size));
            if let Some((_, c)) = cut
                && (size - c).min_element() < r.short_m.0
            {
                continue;
            }
            self.room.floor = Floor { size, cut };
            self.room.walls = self.room.floor.walls();
            return Some(());
        }
        self.fail("no floor within the ranges")
    }

    fn ceiling(&mut self) {
        let u: f32 = self.rng.random();
        self.room.ceiling_m = if u < 0.6 {
            self.rng.random_range(2.40..2.50)
        } else if u < 0.9 {
            self.rng.random_range(2.6..3.2)
        } else if self.rng.random_bool(0.5) {
            2.44
        } else {
            2.74
        };
    }

    fn doors(&mut self) -> Option<()> {
        let spec = self.recipe.doors.clone();
        let n = count(self.rng, spec.count);
        let doorless = !spec.hall && self.rng.random_bool(f64::from(spec.doorless));
        for i in 0..n {
            let front = spec.hall && i == 0;
            let leafless = doorless && i == n - 1;
            let mut placed = false;
            for _ in 0..40 {
                let w = self.rng.random_range(0..self.room.walls.len());
                let wall = self.room.walls[w];
                let leaf_w = if front {
                    *[0.9f32, 1.0].choose(self.rng)?
                } else {
                    0.9
                };
                let width = if leafless {
                    between(self.rng, spec.opening_m)
                } else {
                    leaf_w + 0.04
                };
                let corner = triangle(self.rng, (0.10, 0.15, 0.30));
                if wall.length() < width + corner + 0.35 {
                    continue;
                }
                let from_start = self.rng.random_bool(0.5);
                let along = if from_start {
                    corner + width / 2.0
                } else {
                    wall.length() - corner - width / 2.0
                };
                let clash = self.room.doors.iter().any(|d| {
                    let walls = &self.room.walls;
                    d.middle(walls).distance(wall.at(along)) < (d.width_m + width) / 2.0 + 0.6
                });
                if clash {
                    continue;
                }
                let into_room = if front {
                    self.rng.random_bool(0.3)
                } else {
                    !spec.hall
                };
                let leaf = if leafless {
                    None
                } else {
                    Some(self.leaf(front, leaf_w, corner, from_start, into_room))
                };
                let door = Door {
                    wall: w,
                    along_m: along,
                    width_m: width,
                    height_m: self
                        .rng
                        .random_range(2.0..2.1f32)
                        .min(self.room.ceiling_m - 0.2),
                    leaf,
                    front,
                };
                let walls = &self.room.walls;
                if let Some(sweep) = door.sweep(walls) {
                    let mut others = self.room.doors.iter().filter_map(|d| d.sweep(walls));
                    if others.any(|o| o.meets_sweep(&sweep)) {
                        continue;
                    }
                }
                self.keep_door(&door);
                self.room.doors.push(door);
                placed = true;
                break;
            }
            if !placed {
                return self.fail("no wall for a door");
            }
        }
        Some(())
    }

    fn leaf(
        &mut self,
        front: bool,
        width: f32,
        corner: f32,
        from_start: bool,
        into_room: bool,
    ) -> Leaf {
        let mass = if front {
            self.rng.random_range(40.0..70.0)
        } else if self.rng.random_bool(0.95) {
            self.rng.random_range(8.0..15.0)
        } else {
            self.rng.random_range(20.0..35.0)
        };
        // Past square it meets the wall beside it.
        let stop = (-(corner - 0.03) / width).clamp(-1.0, 1.0).acos();
        Leaf {
            width_m: width,
            thickness_m: if front { 0.065 } else { 0.04 },
            mass_kg: mass,
            latch_side: if from_start { 1.0 } else { -1.0 },
            into_room,
            open_rad: stop.min(95f32.to_radians()) - 0.03,
            start_rad: 0.0,
            handle_height_m: self.rng.random_range(0.95..1.05),
            // Unlatched and without a closer: what its hinges and air take.
            force_n: if front {
                self.rng.random_range(5.0..15.0)
            } else {
                self.rng.random_range(2.0..10.0)
            },
            closes_by_itself: false,
            friction_nm: if front { 0.4 } else { 0.2 },
        }
    }

    fn keep_door(&mut self, door: &Door) {
        let walls = &self.room.walls;
        let wall = walls[door.wall];
        if let (Some(sweep), Some(leaf)) = (door.sweep(walls), &door.leaf) {
            self.keep.push((Keep::Sweep(sweep), None));
            // The leaf opens a little past square, towards its corner.
            let hinge = sweep.hinge;
            let at = hinge - wall.along() * leaf.latch_side * 0.06
                + wall.inward() * (leaf.width_m / 2.0);
            let half = Vec2::new(0.07, leaf.width_m / 2.0 + 0.05);
            let rect = Rect::new(at, yaw_of(wall.inward()), half);
            self.keep.push((Keep::Rect(rect), None));
        }
        self.keep.push((Keep::Rect(door.front(walls)), None));
    }

    fn wall_space(&mut self) -> Option<()> {
        let Some(size) = self.config.wall_space else {
            return Some(());
        };
        for _ in 0..100 {
            let w = self.rng.random_range(0..self.room.walls.len());
            let wall = self.room.walls[w];
            let room = wall.length() - size.x;
            if room < 0.0 {
                continue;
            }
            let along = size.x / 2.0 + self.rng.random_range(0.0..=room);
            let at = wall.at(along) + wall.inward() * (size.y / 2.0);
            let rect = Rect::new(at, yaw_of(wall.inward()), size / 2.0);
            let walls = &self.room.walls;
            let on_floor = rect
                .samples(0.1)
                .iter()
                .all(|&p| self.room.floor.holds(p, 0.0));
            let radiators = self
                .room
                .radiators
                .iter()
                .all(|(r, _, _)| !r.meets(&rect, 0.0));
            let doors = self.room.doors.iter().all(|d| {
                !d.front(walls).meets(&rect, 0.05) && d.sweep(walls).is_none_or(|s| !s.meets(&rect))
            });
            if on_floor && radiators && doors {
                self.keep.push((Keep::Rect(rect), None));
                self.room.wall_space = Some(rect);
                return Some(());
            }
        }
        self.fail("no wall space")
    }

    fn windows(&mut self) -> Option<()> {
        let spec = self.recipe.windows.clone();
        if !self.rng.random_bool(f64::from(spec.chance.clamp(0.0, 1.0))) {
            return Some(());
        }
        let walls = self.room.walls.clone();
        let long: Vec<usize> = (0..walls.len())
            .filter(|&w| walls[w].length() > spec.width_m.0 + 0.5)
            .collect();
        let without_doors: Vec<usize> = long
            .iter()
            .copied()
            .filter(|&w| self.room.doors.iter().all(|d| d.wall != w))
            .collect();
        let outside = if without_doors.is_empty() {
            long
        } else {
            without_doors
        };
        let Some(&first) = outside.choose(self.rng) else {
            return self.fail("no wall for a window");
        };
        let mut chosen = vec![first];
        let others: Vec<usize> = outside.iter().copied().filter(|&w| w != first).collect();
        if !others.is_empty() && self.rng.random_bool(0.3) {
            chosen.push(*others.choose(self.rng)?);
        }
        let n = count(self.rng, spec.count);
        let area = self.room.floor.area();
        let glass = |room: &Interior| -> f32 {
            room.windows
                .iter()
                .map(|w| w.width_m * (w.head_m - w.sill_m))
                .sum()
        };
        for _ in 0..30 {
            self.room.windows.clear();
            for i in 0..n {
                let w = chosen[i % chosen.len()];
                let wall = walls[w];
                let width = between(self.rng, spec.width_m).min(wall.length() - 0.4);
                if width < spec.width_m.0 * 0.8 {
                    continue;
                }
                let along = between(
                    self.rng,
                    (0.2 + width / 2.0, wall.length() - 0.2 - width / 2.0),
                );
                let near = |o_wall: usize, o_along: f32, o_width: f32| {
                    o_wall == w && (o_along - along).abs() < (o_width + width) / 2.0 + 0.3
                };
                let crowded = self
                    .room
                    .doors
                    .iter()
                    .any(|d| near(d.wall, d.along_m, d.width_m))
                    || self
                        .room
                        .windows
                        .iter()
                        .any(|o| near(o.wall, o.along_m, o.width_m));
                if crowded {
                    continue;
                }
                let sill = between(self.rng, spec.sill_m);
                let head = between(self.rng, spec.head_m).min(self.room.ceiling_m - 0.15);
                self.room.windows.push(Window {
                    wall: w,
                    along_m: along,
                    width_m: width,
                    sill_m: sill,
                    head_m: head,
                });
            }
            if self.room.windows.len() >= spec.count.0 as usize
                && glass(&self.room) >= spec.glass_share * area
            {
                break;
            }
        }
        if self.room.windows.len() < spec.count.0 as usize
            || glass(&self.room) < spec.glass_share * area
        {
            return self.fail("no room for windows");
        }
        for window in self.room.windows.clone() {
            if !self.rng.random_bool(f64::from(self.recipe.radiator)) {
                continue;
            }
            let wall = walls[window.wall];
            let width = window.width_m * self.rng.random_range(0.6..1.0);
            let depth = self.rng.random_range(0.08..0.12);
            let bottom = self.rng.random_range(0.10..0.15);
            let top = (bottom + self.rng.random_range(0.3..0.6f32)).min(window.sill_m - 0.05);
            if top - bottom < 0.2 {
                continue;
            }
            let at = wall.at(window.along_m) + wall.inward() * (depth / 2.0 + 0.03);
            let rect = Rect::new(
                at,
                yaw_of(wall.inward()),
                Vec2::new(width / 2.0, depth / 2.0),
            );
            self.keep
                .push((Keep::Below(rect.front(0.05), top + 0.05), None));
            self.room.radiators.push((rect, bottom, top));
        }
        Some(())
    }

    /// Whether a piece may stand there: on the floor, clear of furniture (except `allowed`), of
    /// what must stay free, and of windows if it is high.
    fn fits(&self, rect: &Rect, height: f32, base: f32, allowed: &[usize], mat: bool) -> bool {
        self.fits_legged(rect, height, base, allowed, mat, 0.0)
    }

    fn fits_legged(
        &self,
        rect: &Rect,
        height: f32,
        base: f32,
        allowed: &[usize],
        mat: bool,
        under: f32,
    ) -> bool {
        let legged = under >= 0.08;
        let floor = &self.room.floor;
        let inside = rect.samples(0.1).iter().all(|&p| floor.holds(p, 0.0));
        if !inside {
            return false;
        }
        let walls = &self.room.walls;
        if mat {
            let mats = self.room.furniture.iter().enumerate();
            let mut others = mats.filter(|(i, f)| !allowed.contains(i) && f.is_mat());
            let sweeps = self.room.doors.iter().filter_map(|d| d.sweep(walls));
            // A door's leaf clears a rug of up to 10 mm (D2).
            let thin = height <= 0.010 + 1e-6;
            return !others.any(|(_, f)| f.rect.meets(rect, 0.0))
                && (thin || sweeps.clone().all(|s| !s.meets(rect)));
        }
        let robot = 2.0 * self.config.robot_radius_m + 0.05;
        // Either touching or with room for the robot between (P5), unless one stands on legs
        // that a vacuum gets under.
        let spaced = |other: &Furniture| {
            let pocket = !legged && other.under_m < 0.08 && !other.loose;
            !other.rect.meets(rect, -0.001)
                && (!pocket || other.rect.meets(rect, 0.03) || !other.rect.meets(rect, robot))
        };
        let high = base >= 1.0;
        for (i, f) in self.room.furniture.iter().enumerate() {
            let apart = f.base_m >= base + height || base >= f.base_m + f.height_m;
            if allowed.contains(&i) || f.is_mat() || apart {
                continue;
            }
            if !spaced(f) {
                return false;
            }
        }
        if !high {
            let kept = self.keep.iter().filter(|(k, o)| {
                o.is_none_or(|o| !allowed.contains(&o))
                    && !matches!(k, Keep::Below(_, h) if under >= *h)
            });
            if kept.clone().any(|(k, _)| k.meets(rect)) {
                return false;
            }
            if self
                .room
                .radiators
                .iter()
                .any(|(r, _, top)| under < top + 0.05 && r.meets(rect, 0.0))
            {
                return false;
            }
        }
        self.room.windows.iter().all(|w| {
            height <= w.sill_m - 0.05 || base >= w.head_m || !w.front(walls).meets(rect, 0.0)
        })
    }

    /// Free floor in front of a piece, where it opens, that nothing else may take (C5).
    fn front_depth(&self, index: usize, extra: f32) -> f32 {
        let f = &self.room.furniture[index];
        let r = self.config.robot_radius_m;
        match f.built() {
            Some(b) if !b.moving.is_empty() => (b.travel_m + 2.0 * r + 0.1).max(extra),
            _ => extra,
        }
    }

    /// Where the doors of a piece swing, wide open (rule D7).
    fn swings(&self, index: usize) -> Vec<Rect> {
        let f = &self.room.furniture[index];
        f.built().map_or(Vec::new(), |b| {
            b.moving
                .iter()
                .filter(|m| matches!(m.motion, Motion::Hinge { axis } if axis.y.abs() > 0.5))
                .filter_map(|m| m.footprint(m.limits.1, &f.rect))
                .collect()
        })
    }

    fn front_fits(&self, index: usize, depth: f32) -> bool {
        let f = &self.room.furniture[index];
        let front = f.rect.front(depth);
        let inside = front
            .samples(0.1)
            .iter()
            .all(|&p| self.room.floor.holds(p, 0.0));
        let clear = self.room.furniture.iter().enumerate().all(|(i, o)| {
            i == index
                || o.is_mat()
                || o.loose
                || o.base_m >= 1.0
                || self.group[i] == Some(index)
                || o.under_m >= f.height_m
                || !o.rect.meets(&front, -0.001)
        });
        inside && clear
    }

    fn add(
        &mut self,
        mut furniture: Furniture,
        group: Option<usize>,
        item: Option<usize>,
    ) -> usize {
        furniture.partner = furniture.partner.or(group);
        self.room.furniture.push(furniture);
        self.group.push(group);
        self.items.push(item);
        self.room.furniture.len() - 1
    }

    fn remove_last(&mut self) {
        self.room.furniture.pop();
        self.group.pop();
        self.items.pop();
    }

    fn named(&self, name: &str) -> Vec<usize> {
        (0..self.room.furniture.len())
            .filter(|&i| self.room.furniture[i].name == name)
            .collect()
    }

    /// A piece with its back to a wall, `along` it, with a gap behind.
    fn on_wall(&self, w: usize, along: f32, size: Vec2, gap: f32) -> Rect {
        let wall = self.room.walls[w];
        let at = wall.at(along) + wall.inward() * (size.y / 2.0 + gap);
        Rect::new(at, yaw_of(wall.inward()), size / 2.0)
    }

    fn kitchen(&mut self, spec: &crate::recipe::Kitchen) -> Option<()> {
        let placed = self.counters(spec)?;
        if self.rng.random_bool(f64::from(spec.wall_cabinets)) {
            self.wall_cabinets(&placed, &spec.fittings);
        }
        Some(())
    }

    /// The run of kitchen modules, from the first wall and shape that work.
    fn counters(&mut self, spec: &crate::recipe::Kitchen) -> Option<Vec<usize>> {
        let walls = self.room.walls.clone();
        let depth = between(self.rng, spec.depth_m);
        let height = self.rng.random_range(0.85..0.90);
        let plinth = self.rng.random_range(0.10..0.15);
        let r = self.config.robot_radius_m;
        let aisle = (spec.fittings.travel_m + 2.0 * r + 0.1).max(1.07);
        let (s1, s2, s3, s4) = spec.shapes;
        let mut shapes = vec![(s1, 1usize)];
        if self.room.floor.cut.is_none() {
            shapes.push((s2, 2));
            if self.chosen.is_empty() {
                shapes.extend([(s3, 3), (s4, 4)]);
            }
        }
        let shape = *weighted(self.rng, &shapes);
        let n = walls.len();
        let first = self.rng.random_range(0..n);
        let mut why = "";
        // The chosen shape from every wall, then an L and a single row.
        let mut fallback = vec![shape];
        if self.room.floor.cut.is_none() && shape != 2 {
            fallback.push(2);
        }
        if shape != 1 {
            fallback.push(1);
        }
        let plans: Vec<(usize, usize)> = fallback
            .into_iter()
            .flat_map(|shape| (0..n).map(move |k| (shape, (first + k) % n)))
            .collect();
        for (shape, start) in plans {
            let runs: Vec<usize> = match shape {
                1 => vec![start],
                2 => vec![start, (start + 1) % n],
                3 => vec![start, (start + 2) % n],
                _ => vec![start, (start + 1) % n, (start + 2) % n],
            };
            // Rows that face each other need the aisle between them.
            if shape >= 3 {
                let (a, b) = (walls[start], walls[(start + 2) % n]);
                if (b.from - a.from).dot(a.inward()).abs() < 2.0 * depth + aisle {
                    why = "too narrow for two rows";
                    continue;
                }
            }
            if runs.iter().any(|&w| walls[w].length() < 1.2) {
                why = "walls too short for a kitchen";
                continue;
            }
            // What the walls of the run hold, less their corners and doors.
            let usable: f32 = runs
                .iter()
                .enumerate()
                .map(|(k, &w)| {
                    let corners = if k > 0 && shape != 3 { depth } else { 0.0 }
                        + if k + 1 < runs.len() && shape != 3 {
                            depth
                        } else {
                            0.0
                        };
                    let doors: f32 = self
                        .room
                        .doors
                        .iter()
                        .filter(|d| d.wall == w)
                        .map(|d| d.width_m + 0.4)
                        .sum();
                    (walls[w].length() - corners - doors).max(0.0)
                })
                .sum();
            let target = between(self.rng, spec.counter_m).max(2.8).min(usable - 0.2);
            // Fridge at one end, a landing, the sink, the dishwasher beside it, prep counter, hob and
            // a landing, made shorter until they fit.
            let mut sink_w = *[0.6f32, 0.8].choose(self.rng)?;
            let mut landing = if sink_w < 0.7 {
                0.8
            } else {
                *[0.6f32, 0.8].choose(self.rng)?
            };
            let mut end = 0.4f32;
            let mut dishwasher = self.rng.random_bool(f64::from(spec.dishwasher));
            let mut pantry = self.rng.random_bool(f64::from(spec.pantry));
            let total = |sink: f32, landing: f32, end: f32, dw: bool, pantry: bool| {
                0.6 + landing
                    + sink
                    + if dw { 0.6 } else { 0.0 }
                    + 0.3
                    + 0.6
                    + end
                    + if pantry { 0.6 } else { 0.0 }
            };
            for step in 0..6 {
                if total(sink_w, landing, end, dishwasher, pantry) <= target {
                    break;
                }
                match step {
                    0 => pantry = false,
                    1 => landing = 0.6,
                    2 => end = 0.3,
                    3 => dishwasher = false,
                    4 => sink_w = 0.6,
                    _ => landing = 0.4,
                }
            }
            if total(sink_w, landing, end, dishwasher, pantry) > target + 1e-3 {
                why = "the kitchen run doesn't fit";
                continue;
            }
            let mut modules: Vec<(&'static str, f32)> =
                vec![("fridge", 0.6), ("counter", landing), ("sink", sink_w)];
            if dishwasher {
                modules.push(("dishwasher", 0.6));
            }
            let mut prep = target - total(sink_w, landing, end, dishwasher, pantry) + 0.3;
            while prep >= 0.3 - 1e-3 {
                let fitting: Vec<f32> = [0.3f32, 0.4, 0.6, 0.8]
                    .into_iter()
                    .filter(|&w| w <= prep + 1e-3)
                    .collect();
                let w = *fitting.choose(self.rng).unwrap_or(&0.3);
                modules.push(("counter", w));
                prep -= w;
            }
            modules.push(("hob", 0.6));
            modules.push(("counter", end));
            if pantry {
                modules.insert(0, ("pantry", 0.6));
            }
            // Shorter runs when the walls have doors and windows in the way.
            let mut variants = vec![modules.clone()];
            let drop = |list: &Vec<(&'static str, f32)>, name: &str| -> Vec<(&'static str, f32)> {
                list.iter().copied().filter(|m| m.0 != name).collect()
            };
            variants.push(drop(variants.last().expect("one"), "pantry"));
            variants.push(drop(variants.last().expect("one"), "dishwasher"));
            if shape == 1 {
                // Along one wall the triangle legs fix the middle of the run; more counter goes
                // after the hob.
                variants = [(dishwasher, pantry), (dishwasher, false), (false, false)]
                    .into_iter()
                    .map(|(dw, pantry)| self.one_wall(dw, pantry, target))
                    .collect();
            }
            let lean = vec![
                ("fridge", 0.6),
                ("counter", 0.4),
                ("sink", 0.6),
                ("counter", 0.3),
                ("hob", 0.6),
                ("counter", 0.3),
            ];
            variants.push(lean);
            let before = self.room.furniture.len();
            let mut placed = None;
            for list in &variants {
                if let Some(done) =
                    self.lay_run(&runs, shape, list, depth, height, plinth, &spec.fittings)
                {
                    placed = Some(done);
                    break;
                }
                while self.room.furniture.len() > before {
                    self.remove_last();
                }
            }
            let Some(placed) = placed else {
                why = "the kitchen run doesn't fit";
                continue;
            };
            let opening: Vec<usize> = placed
                .iter()
                .copied()
                .filter(|&i| {
                    self.room.furniture[i]
                        .built()
                        .is_some_and(|b| !b.moving.is_empty())
                })
                .collect();
            let problem = if !opening.iter().all(|&i| self.front_fits(i, aisle)) {
                Some("no aisle in front of the counters")
            } else if !self.triangle_ok(&placed) {
                Some("the work triangle is out of its ranges")
            } else {
                None
            };
            if let Some(problem) = problem {
                why = problem;
                while self.room.furniture.len() > before {
                    self.remove_last();
                }
                continue;
            }
            for i in opening {
                self.keep.push((
                    Keep::Rect(self.room.furniture[i].rect.front(aisle)),
                    Some(i),
                ));
            }
            return Some(placed);
        }
        self.why = why.into();
        None
    }

    /// Fridge, sink, hob in a row with legs of 1.22 to 2.74 m, and counters after the hob up to
    /// `length` in all.
    fn one_wall(
        &mut self,
        dishwasher: bool,
        pantry: bool,
        length: f32,
    ) -> Vec<(&'static str, f32)> {
        let mut list: Vec<(&'static str, f32)> = if pantry {
            vec![("pantry", 0.6)]
        } else {
            vec![]
        };
        if dishwasher {
            list.extend([
                ("fridge", 0.6),
                ("counter", 0.6),
                ("sink", 0.8),
                ("dishwasher", 0.6),
            ]);
        } else if self.rng.random_bool(0.5) {
            list.extend([
                ("fridge", 0.6),
                ("counter", 0.8),
                ("sink", 0.6),
                ("counter", 0.4),
                ("counter", 0.3),
            ]);
        } else {
            list.extend([
                ("fridge", 0.6),
                ("counter", 0.6),
                ("sink", 0.8),
                ("counter", 0.6),
            ]);
        }
        list.push(("hob", 0.6));
        let mut rest = length - list.iter().map(|m| m.1).sum::<f32>();
        list.push(("counter", 0.3));
        rest -= 0.3;
        while rest >= 0.3 - 1e-3 {
            let fitting: Vec<f32> = [0.3f32, 0.4, 0.6, 0.8]
                .into_iter()
                .filter(|&w| w <= rest + 1e-3)
                .collect();
            let w = *fitting.choose(self.rng).unwrap_or(&0.3);
            list.push(("counter", w));
            rest -= w;
        }
        list
    }

    /// Modules along the walls of the run, in order, past doors and windows; and a corner piece
    /// where the run turns, so that the fronts on both sides have room to open.
    #[allow(clippy::too_many_arguments)]
    fn lay_run(
        &mut self,
        runs: &[usize],
        shape: usize,
        modules: &[(&str, f32)],
        depth: f32,
        height: f32,
        plinth: f32,
        fittings: &Fittings,
    ) -> Option<Vec<usize>> {
        let walls = self.room.walls.clone();
        let mut placed = Vec::new();
        let mut m = 0;
        for (k, &w) in runs.iter().enumerate() {
            let wall = walls[w];
            let mut s = if k > 0 && shape != 3 {
                depth + 0.002
            } else {
                0.002
            };
            let corner = k + 1 < runs.len() && shape != 3;
            let end = wall.length() - if corner { depth } else { 0.0 } - 0.002;
            while m < modules.len() {
                let (name, width) = modules[m];
                if s + width > end {
                    break;
                }
                let rect = self.on_wall(w, s + width / 2.0, Vec2::new(width, depth), 0.002);
                let tall = matches!(name, "fridge" | "pantry");
                let h = if tall {
                    self.rng
                        .random_range(1.8..2.0f32)
                        .min(self.room.ceiling_m - 0.1)
                } else {
                    height
                };
                if !self.fits(&rect, h, 0.0, &placed, false) {
                    s += 0.05;
                    continue;
                }
                let built = self.module(name, width, depth, h, plinth, fittings);
                let class = match name {
                    "fridge" => "refrigerator",
                    "sink" => "sink",
                    "hob" => "oven",
                    "dishwasher" => "dishwasher",
                    _ => "cupboard",
                };
                placed.push(self.add(kitchen_piece(name, class, rect, h, built), None, None));
                s += width;
                m += 1;
            }
            // Close a gap to the corner or the wall that would gather dust (P5), with a narrow
            // counter.
            let gap = end - s;
            let last = placed.last().map(|&i: &usize| self.room.furniture[i].rect);
            if gap > 0.03 && gap < 0.6 && last.is_some_and(|r| wall.distance(r.at) < depth) {
                let rect = self.on_wall(w, s + gap / 2.0, Vec2::new(gap, depth), 0.002);
                if self.fits(&rect, height, 0.0, &placed, false) {
                    let built = self.module("counter", gap, depth, height, plinth, fittings);
                    placed.push(self.add(
                        kitchen_piece("counter", "cupboard", rect, height, built),
                        None,
                        None,
                    ));
                }
            }
            if corner {
                let rect = self.on_wall(
                    w,
                    wall.length() - depth / 2.0 - 0.001,
                    Vec2::splat(depth),
                    0.002,
                );
                if !self.fits(&rect, height, 0.0, &placed, false) {
                    return None;
                }
                let built = self.module("corner", depth, depth, height, plinth, fittings);
                placed.push(self.add(
                    kitchen_piece("counter", "cupboard", rect, height, built),
                    None,
                    None,
                ));
            }
        }
        (m == modules.len()).then_some(placed)
    }

    /// Work triangle legs of 1.22-2.74 m and at most 7.92 m in all, but for short runs along one
    /// wall (F9).
    fn triangle_ok(&self, placed: &[usize]) -> bool {
        let front = |name: &str| {
            placed
                .iter()
                .map(|&i| &self.room.furniture[i])
                .find(|f| f.name == name)
                .map(|f| f.rect.front(0.01).at)
        };
        let (Some(sink), Some(hob), Some(fridge)) = (front("sink"), front("hob"), front("fridge"))
        else {
            return false;
        };
        let pieces = || placed.iter().map(|&i| &self.room.furniture[i]);
        let run: f32 = pieces().map(|f| f.rect.half.x * 2.0).sum();
        let yaw = self.room.furniture[placed[0]].rect.yaw;
        let one_wall = pieces().all(|f| (f.rect.yaw - yaw).abs() < 0.01);
        let legs = [
            sink.distance(hob),
            hob.distance(fridge),
            fridge.distance(sink),
        ];
        (one_wall && run < 3.0)
            || (legs.iter().all(|l| (1.22..=2.74).contains(l)) && legs.iter().sum::<f32>() <= 7.92)
    }

    /// Wall cabinets over the counters, not over the hob or a window. Out of reach: their doors
    /// stay shut.
    fn wall_cabinets(&mut self, under: &[usize], fittings: &Fittings) {
        let bottom = self.rng.random_range(1.40..1.50);
        let top = (bottom + self.rng.random_range(0.6..0.9f32)).min(self.room.ceiling_m);
        for &i in under {
            let f = self.room.furniture[i].clone();
            if !matches!(f.name.as_str(), "counter" | "sink" | "dishwasher") {
                continue;
            }
            let d = self.rng.random_range(0.32..0.37);
            let back = f.rect.world(Vec2::new(0.0, -f.rect.half.y + d / 2.0));
            let rect = Rect::new(back, f.rect.yaw, Vec2::new(f.rect.half.x, d / 2.0));
            if !self.fits(&rect, top, bottom, &[], false) {
                continue;
            }
            let white = Color::srgb(0.92, 0.92, 0.9);
            let cabinet = Cabinet {
                size: Vec3::new(f.rect.half.x * 2.0, top - bottom, d),
                plinth_m: 0.0,
                legs: false,
                rows: vec![(Row::Doors(if f.rect.half.x > 0.35 { 2 } else { 1 }), 1.0)],
                color: white,
                front_color: white,
                fittings: *fittings,
                fixed_fronts: true,
                top_surface: false,
                back: true,
            }
            .build();
            let f = Furniture {
                name: "wall cabinet".into(),
                class: "cupboard".into(),
                rect,
                base_m: bottom,
                height_m: top - bottom,
                under_m: bottom,
                surfaces: Vec::new(),
                look: Look::Built(Box::new(cabinet)),
                loose: false,
                wall_gap_m: Some(0.002),
                partner: None,
            };
            self.add(f, Some(i), None);
        }
    }

    fn module(
        &mut self,
        name: &str,
        width: f32,
        depth: f32,
        height: f32,
        plinth: f32,
        fit: &Fittings,
    ) -> Built {
        let white = Color::srgb(0.93, 0.93, 0.91);
        let fronts = [
            white,
            Color::srgb(0.35, 0.42, 0.38),
            Color::srgb(0.6, 0.5, 0.4),
        ];
        let fronts = *fronts.choose(self.rng).expect("not empty");
        let worktop = Color::srgb(0.55, 0.45, 0.35);
        let doors = if width > 0.5 { 2 } else { 1 };
        let rows = match name {
            "fridge" => vec![(Row::Doors(1), 1.0)],
            "pantry" => vec![(Row::Doors(1), 0.5), (Row::Doors(1), 0.5)],
            "dishwasher" => vec![(Row::Flap, 1.0)],
            "hob" => vec![(Row::Flap, 0.75), (Row::Drawers(1), 0.25)],
            "sink" => vec![(Row::Doors(doors), 1.0)],
            "corner" => vec![(Row::Open, 1.0)],
            _ if self.rng.random_bool(0.5) => {
                vec![
                    (Row::Drawers(1), 0.45),
                    (Row::Drawers(1), 0.3),
                    (Row::Drawers(1), 0.25),
                ]
            }
            _ => vec![(Row::Doors(doors), 0.78), (Row::Drawers(1), 0.22)],
        };
        let mut fit = *fit;
        if name == "fridge" {
            fit.catch_n = self.rng.random_range(20.0..40.0);
            fit.door_deg = 120.0;
            fit.handle_height_m = Some(self.rng.random_range(0.9..1.1));
        }
        let tall = matches!(name, "fridge" | "pantry");
        let front_color = match name {
            "fridge" | "dishwasher" => white,
            "hob" => Color::srgb(0.1, 0.1, 0.1),
            _ => fronts,
        };
        let mut built = Cabinet {
            size: Vec3::new(
                width - 0.004,
                if tall { height } else { height - 0.03 },
                depth - 0.02,
            ),
            plinth_m: if name == "fridge" { 0.02 } else { plinth },
            legs: false,
            rows,
            color: if name == "fridge" {
                white
            } else {
                Color::srgb(0.85, 0.85, 0.83)
            },
            front_color,
            fittings: fit,
            fixed_fronts: false,
            top_surface: false,
            back: true,
        }
        .build();
        // Back by a centimetre, so that the worktop overhangs the fronts.
        for p in &mut built.panels {
            p.center.z -= 0.01;
        }
        for m in &mut built.moving {
            m.origin.z -= 0.01;
        }
        for s in &mut built.surfaces {
            s.at.z -= 0.01;
        }
        built.size = Vec3::new(width, height, depth);
        if tall {
            return built;
        }
        let top_y = height - 0.015;
        let board =
            |name: &str, center: Vec3, size: Vec3, stuff: Stuff, color: Color| built::Panel {
                name: name.into(),
                center,
                size,
                stuff,
                color,
            };
        if name == "sink" {
            let bowl = Vec2::new(width - 0.16, 0.40);
            let steel = Color::srgb(0.7, 0.7, 0.72);
            let (bz, deep) = (0.02, 0.18);
            let back_len = depth / 2.0 - bowl.y / 2.0 + bz;
            let front_len = depth / 2.0 - bowl.y / 2.0 - bz;
            let side = (width - bowl.x) / 2.0;
            built.panels.extend([
                board(
                    "worktop",
                    Vec3::new(0.0, top_y, -depth / 2.0 + back_len / 2.0),
                    Vec3::new(width, 0.03, back_len),
                    Stuff::Oak,
                    worktop,
                ),
                board(
                    "worktop",
                    Vec3::new(0.0, top_y, depth / 2.0 - front_len / 2.0),
                    Vec3::new(width, 0.03, front_len),
                    Stuff::Oak,
                    worktop,
                ),
                board(
                    "worktop",
                    Vec3::new(-(width / 2.0 - side / 2.0), top_y, bz),
                    Vec3::new(side, 0.03, bowl.y),
                    Stuff::Oak,
                    worktop,
                ),
                board(
                    "worktop",
                    Vec3::new(width / 2.0 - side / 2.0, top_y, bz),
                    Vec3::new(side, 0.03, bowl.y),
                    Stuff::Oak,
                    worktop,
                ),
                board(
                    "bowl",
                    Vec3::new(0.0, top_y - deep, bz),
                    Vec3::new(bowl.x, 0.01, bowl.y),
                    Stuff::Steel,
                    steel,
                ),
            ]);
            for s in [-1.0, 1.0] {
                built.panels.push(board(
                    "bowl",
                    Vec3::new(s * (bowl.x / 2.0 - 0.005), top_y - deep / 2.0, bz),
                    Vec3::new(0.01, deep, bowl.y),
                    Stuff::Steel,
                    steel,
                ));
                built.panels.push(board(
                    "bowl",
                    Vec3::new(0.0, top_y - deep / 2.0, bz + s * (bowl.y / 2.0 - 0.005)),
                    Vec3::new(bowl.x, deep, 0.01),
                    Stuff::Steel,
                    steel,
                ));
            }
            // The cupboard under the bowl has room for the bowl only above its shelf.
            for s in &mut built.surfaces {
                s.clear_m = s.clear_m.min(height - deep - s.at.y - 0.05);
            }
            built.surfaces.push(Surface {
                name: "sink".into(),
                at: Vec3::new(0.0, top_y - deep + 0.005, bz),
                half: bowl / 2.0 - 0.02,
                clear_m: deep,
                behind: None,
            });
        } else {
            let (color, stuff) = if name == "hob" {
                (Color::srgb(0.05, 0.05, 0.05), Stuff::Ceramic)
            } else {
                (worktop, Stuff::Oak)
            };
            built.panels.push(board(
                "worktop",
                Vec3::new(0.0, top_y, 0.0),
                Vec3::new(width, 0.03, depth),
                stuff,
                color,
            ));
            built.surfaces.push(Surface {
                name: if name == "hob" { "hob" } else { "top" }.into(),
                at: Vec3::new(0.0, height, 0.0),
                half: Vec2::new(width / 2.0 - 0.02, depth / 2.0 - 0.02),
                clear_m: 0.5,
                behind: None,
            });
        }
        built
    }

    fn item(&mut self, index: usize) -> Option<()> {
        if self.decided.contains(&index) {
            return Some(());
        }
        let item = self.recipe.furniture[index].clone();
        let present = |name: &String| self.room.furniture.iter().any(|f| &f.name == name);
        if !item.with.iter().all(present) || item.without.iter().any(present) {
            return Some(());
        }
        if !self.chosen.contains(&index) && !self.rng.random_bool(f64::from(item.p.clamp(0.0, 1.0)))
        {
            return Some(());
        }
        if let Some(mate) = self.facing_mate(index) {
            return self.pair(index, mate);
        }
        let n = count(self.rng, item.n);
        let mut placed = 0;
        for k in 0..n {
            if self.place(&item, index, k).is_some() {
                placed += 1;
            } else if let Some(or) = &item.or {
                let other = Item {
                    place: or.clone(),
                    ..item.clone()
                };
                if self.place(&other, index, k).is_some() {
                    placed += 1;
                }
            }
        }
        if item.p >= 1.0 && placed == 0 {
            return self.fail(format!("no place for the {}", item.name));
        }
        Some(())
    }

    /// The item placed facing this one, such as the TV bench of a sofa, if the room gets it.
    fn facing_mate(&mut self, index: usize) -> Option<usize> {
        let name = &self.recipe.furniture[index].name;
        let mate = self
            .recipe
            .furniture
            .iter()
            .position(|it| matches!(&it.place, Spot::Facing { of, .. } if of == name))?;
        let item = &self.recipe.furniture[mate];
        let present = |name: &String| self.room.furniture.iter().any(|f| &f.name == name);
        let wanted = item.with.iter().all(present) && !item.without.iter().any(present);
        let chosen = wanted && self.rng.random_bool(f64::from(item.p.clamp(0.0, 1.0)));
        self.decided.push(mate);
        chosen.then_some(mate)
    }

    /// Two pieces that face each other, such as a sofa and its TV bench, placed together: a
    /// spot for the first is kept only if the second fits across from it.
    fn pair(&mut self, first: usize, second: usize) -> Option<()> {
        let (a, b) = (
            self.recipe.furniture[first].clone(),
            self.recipe.furniture[second].clone(),
        );
        for _ in 0..30 {
            let (pieces, keeps) = (self.room.furniture.len(), self.keep.len());
            if self.place(&a, first, 0).is_none() {
                continue;
            }
            if self.place(&b, second, 0).is_some() {
                return Some(());
            }
            while self.room.furniture.len() > pieces {
                self.remove_last();
            }
            self.keep.truncate(keeps);
        }
        // The second on a wall and the first across from it: against the far wall, or out in
        // the room with a walkway behind.
        if let Spot::Facing { distance, .. } = &b.place {
            let wall = Item {
                place: Spot::Wall,
                ..b.clone()
            };
            let across = Item {
                place: Spot::FrontOf {
                    of: b.name.clone(),
                    gap: *distance,
                },
                ..a.clone()
            };
            for _ in 0..30 {
                let (pieces, keeps) = (self.room.furniture.len(), self.keep.len());
                if self.place(&wall, second, 0).is_none() {
                    continue;
                }
                if let Some(i) = self.place(&across, first, 0) {
                    let rect = self.room.furniture[i].rect;
                    let behind = self.behind(&rect);
                    if behind <= 0.1 || behind >= 0.9 {
                        return Some(());
                    }
                }
                while self.room.furniture.len() > pieces {
                    self.remove_last();
                }
                self.keep.truncate(keeps);
            }
        }
        if self.place(&a, first, 0).is_some() {
            return Some(());
        }
        if a.p >= 1.0 {
            return self.fail(format!("no place for the {}", a.name));
        }
        Some(())
    }

    /// Look, size, free height under it, surfaces and class of a piece.
    fn make(
        &mut self,
        make: &Make,
        item: &Item,
        of: Option<&Furniture>,
    ) -> Option<(Look, Vec3, f32, Vec<Surface>, String)> {
        let class = item.class.clone().unwrap_or_else(|| item.name.clone());
        let woods = [
            Color::srgb(0.55, 0.4, 0.26),
            Color::srgb(0.75, 0.62, 0.45),
            Color::srgb(0.9, 0.9, 0.88),
            Color::srgb(0.25, 0.25, 0.27),
        ];
        let wood = *woods.choose(self.rng)?;
        let built = |b: Built, class: String| {
            let (size, under, surfaces) = (b.size, b.under_m, b.surfaces.clone());
            (Look::Built(Box::new(b)), size, under, surfaces, class)
        };
        Some(match make {
            Make::Object(ids) => {
                let i = self.objects.find(ids.choose(self.rng)?)?;
                let object = &self.objects.all[i];
                let class = item
                    .class
                    .clone()
                    .unwrap_or_else(|| object.spec.class.clone());
                (Look::Object(i), object.size(), 0.0, Vec::new(), class)
            }
            Make::Cabinet {
                w,
                h,
                d,
                plinth,
                legs,
                rows,
                fittings,
                top,
                back,
                fixed,
            } => {
                let size = Vec3::new(
                    between(self.rng, *w),
                    between(self.rng, *h).min(self.room.ceiling_m - 0.1),
                    between(self.rng, *d),
                );
                let cabinet = Cabinet {
                    size,
                    plinth_m: *plinth,
                    legs: *legs,
                    rows: rows.clone(),
                    color: wood,
                    front_color: wood,
                    fittings: *fittings,
                    fixed_fronts: *fixed,
                    top_surface: *top,
                    back: *back,
                };
                built(cabinet.build(), class)
            }
            Make::Table { w, d, h } => {
                let mut wide = between(self.rng, *w);
                // A coffee table is half to two thirds of the sofa it stands before (F4).
                if item.name == "coffee table"
                    && let Some(sofa) = of
                {
                    let sofa_w = sofa.rect.half.x * 2.0;
                    wide = sofa_w * self.rng.random_range(0.52..0.68);
                }
                let size = Vec3::new(wide, between(self.rng, *h), between(self.rng, *d));
                built(built::table(size, wood, Stuff::Oak), class)
            }
            Make::Bed {
                widths,
                length,
                top,
            } => {
                let width = *widths.choose(self.rng)?;
                let covers = [
                    Color::srgb(0.85, 0.85, 0.9),
                    Color::srgb(0.5, 0.6, 0.75),
                    Color::srgb(0.7, 0.55, 0.5),
                ];
                let cover = *covers.choose(self.rng)?;
                let top = between(self.rng, *top);
                let head = self.rng.random_range(0.8..1.05);
                built(
                    built::bed(Vec2::new(width, *length), top, head, wood, cover),
                    class,
                )
            }
            Make::Screen { inches, foot } => {
                let diag = self.screen_inches(*inches) * 0.0254;
                built(built::screen(0.872 * diag, 0.49 * diag, *foot), class)
            }
            Make::Tub {
                w,
                h,
                d,
                stuff,
                lid,
            } => {
                let size = Vec3::new(
                    between(self.rng, *w),
                    between(self.rng, *h),
                    between(self.rng, *d),
                );
                let colors = [Color::srgb(0.9, 0.9, 0.9), Color::srgb(0.4, 0.6, 0.8)];
                let color = if *stuff == Stuff::Plastic {
                    *colors.choose(self.rng)?
                } else {
                    wood
                };
                built(built::tub(size, *stuff, color, *lid), class)
            }
            Make::Bench { w, h, d } => {
                let size = Vec3::new(
                    between(self.rng, *w),
                    between(self.rng, *h),
                    between(self.rng, *d),
                );
                built(built::bench(size, wood), class)
            }
            Make::OfficeChair => {
                let colors = [Color::srgb(0.1, 0.1, 0.12), Color::srgb(0.2, 0.3, 0.5)];
                built(built::office_chair(*colors.choose(self.rng)?), class)
            }
            Make::FloorLamp { h } => {
                let lamp = built::floor_lamp(between(self.rng, *h), Color::srgb(0.95, 0.9, 0.8));
                built(lamp, class)
            }
            Make::CoatRail { w, h } => built(
                built::coat_rail(between(self.rng, *w), between(self.rng, *h)),
                class,
            ),
            Make::Mat { sizes, thick } => {
                let (a, b) = *sizes.choose(self.rng)?;
                let colors = [
                    Color::srgb(0.6, 0.25, 0.2),
                    Color::srgb(0.3, 0.35, 0.5),
                    Color::srgb(0.7, 0.65, 0.55),
                    Color::srgb(0.35, 0.3, 0.25),
                ];
                let color = *colors.choose(self.rng)?;
                let t = between(self.rng, *thick);
                let size = Vec3::new(a.max(b), t, a.min(b));
                (
                    Look::Mat {
                        color,
                        thickness_m: t,
                    },
                    size,
                    0.0,
                    Vec::new(),
                    class,
                )
            }
        })
    }

    /// A TV's diagonal that suits the sofa facing it (F3).
    fn screen_inches(&mut self, inches: (f32, f32, f32)) -> f32 {
        let wanted = triangle(self.rng, inches);
        let (Some(&bench), Some(&sofa)) =
            (self.named("tv bench").first(), self.named("sofa").first())
        else {
            return wanted;
        };
        let (b, s) = (
            &self.room.furniture[bench].rect,
            &self.room.furniture[sofa].rect,
        );
        let sofa_front = s.world(Vec2::new(0.0, s.half.y));
        let eye = b.at.distance(sofa_front) + 0.45;
        let low = (eye / 2.45 / 0.0254).max(inches.0);
        let fits_bench = (b.half.x * 2.0 - 0.04) / 0.872 / 0.0254;
        let high = (eye / 1.25 / 0.0254).min(inches.2).min(fits_bench);
        if low <= high {
            wanted.clamp(low, high)
        } else {
            wanted
        }
    }

    fn spot(
        &mut self,
        item: &Item,
        k: usize,
        size: Vec3,
        mat: bool,
        of: Option<&Furniture>,
    ) -> Option<(Rect, f32, Option<f32>)> {
        let half = Vec2::new(size.x, size.z) / 2.0;
        let mut base = 0.0;
        let mut wall_gap = None;
        let gap = if item.name == "sofa" {
            self.rng.random_range(0.01..0.03)
        } else {
            self.rng.random_range(0.005..0.02)
        };
        let rect = match &item.place {
            Spot::Wall | Spot::Corner | Spot::NearDoor { .. } | Spot::UnderWindow => {
                let w = match item.place {
                    Spot::UnderWindow => self.room.windows.choose(self.rng)?.wall,
                    _ => self.rng.random_range(0..self.room.walls.len()),
                };
                let wall = self.room.walls[w];
                if wall.length() < size.x + 0.02 {
                    return None;
                }
                let along = match item.place {
                    Spot::Corner if self.rng.random_bool(0.5) => self.along_wall(w, size.x),
                    Spot::Corner => {
                        let s = self.rng.random_range(0.005..0.02) + size.x / 2.0;
                        if self.rng.random_bool(0.5) {
                            s
                        } else {
                            wall.length() - s
                        }
                    }
                    Spot::UnderWindow => {
                        let windows: Vec<&Window> =
                            self.room.windows.iter().filter(|o| o.wall == w).collect();
                        let window = windows.choose(self.rng)?;
                        let along = window.along_m + self.rng.random_range(-0.2..0.2);
                        along.clamp(size.x / 2.0, wall.length() - size.x / 2.0)
                    }
                    _ => self.along_wall(w, size.x),
                };
                if let Spot::NearDoor { within } = item.place {
                    let door = self.room.doors[0].middle(&self.room.walls);
                    if wall.at(along).distance(door) > within {
                        return None;
                    }
                }
                wall_gap = Some(gap);
                if let Some(hung) = item.hung_m {
                    base = between(self.rng, hung);
                }
                self.on_wall(w, along, half * 2.0, gap)
            }
            Spot::Free | Spot::Middle => {
                let fl = self.room.floor.size;
                let spread = if matches!(item.place, Spot::Middle) {
                    0.2
                } else {
                    0.5
                };
                let at = Vec2::new(
                    self.rng.random_range(-spread..spread) * fl.x,
                    self.rng.random_range(-spread..spread) * fl.y,
                );
                let yaw = self.rng.random_range(0..4) as f32 * FRAC_PI_2
                    + self.rng.random_range(-0.03..0.03);
                Rect::new(at, yaw, half)
            }
            Spot::Facing { distance, .. } => {
                // Back to the wall that the other piece faces, at a distance between fronts.
                let o = of?;
                let front = turn(o.rect.yaw, Vec2::Y);
                let from = o
                    .rect
                    .world(Vec2::new(self.rng.random_range(-0.15..0.15), o.rect.half.y));
                let (w, along, dist) = self.wall_ahead(from, front)?;
                let between_fronts = dist - gap - size.z;
                if between_fronts < distance.0 || between_fronts > distance.1 {
                    return None;
                }
                if along < size.x / 2.0 || along > self.room.walls[w].length() - size.x / 2.0 {
                    return None;
                }
                wall_gap = Some(gap);
                self.on_wall(w, along, half * 2.0, gap)
            }
            Spot::FrontOf { gap, .. } => {
                let o = of?;
                let g = between(self.rng, *gap);
                let at = o.rect.world(Vec2::new(
                    self.rng.random_range(-0.05..0.05),
                    o.rect.half.y + g + half.y,
                ));
                Rect::new(at, o.rect.yaw + PI, half)
            }
            Spot::Beside { gap, head, .. } => {
                let o = of?;
                let taken = self
                    .room
                    .furniture
                    .iter()
                    .filter(|f| f.name == item.name && f.rect.meets(&o.rect, 0.2))
                    .map(|f| o.rect.local(f.rect.at).x.signum())
                    .next();
                let side = match taken {
                    Some(s) => -s,
                    None if self.rng.random_bool(0.5) => 1.0,
                    None => -1.0,
                };
                let _ = k;
                let g = between(self.rng, *gap);
                let z = -o.rect.half.y + half.y;
                let _ = head;
                wall_gap = o.wall_gap_m;
                Rect::new(
                    o.rect
                        .world(Vec2::new(side * (o.rect.half.x + g + half.x), z)),
                    o.rect.yaw,
                    half,
                )
            }
            Spot::Under { .. } if mat => {
                // Under the sofa's front legs and past the coffee table on every side (F5).
                let &sofa = self.named("sofa").first()?;
                let (sofa, table) = (self.room.furniture[sofa].rect, of?.rect);
                let front = turn(sofa.yaw, Vec2::Y);
                let along = turn(sofa.yaw, Vec2::X);
                let back = sofa.world(Vec2::new(
                    0.0,
                    sofa.half.y - self.rng.random_range(0.15..0.3),
                ));
                let reach = table.half.x * turn(table.yaw, Vec2::X).dot(front).abs()
                    + table.half.y * turn(table.yaw, Vec2::Y).dot(front).abs();
                let far = (table.at - back).dot(front) + reach;
                let (long, short) = (size.x.max(size.z), size.x.min(size.z));
                if short < far + 0.15 || long < sofa.half.x * 2.0 {
                    return None;
                }
                let at = back + front * short / 2.0;
                // Centred on the table, or shifted along, still past it (F5).
                let wide = table.half.x * turn(table.yaw, Vec2::X).dot(along).abs()
                    + table.half.y * turn(table.yaw, Vec2::Y).dot(along).abs();
                let room = (long / 2.0 - wide - 0.15).max(0.0);
                let shift =
                    self.rng.random_range(-room..=room) * self.rng.random_range(0..2) as f32;
                let at = at + along * ((table.at - at).dot(along) + shift);
                Rect::new(at, sofa.yaw, Vec2::new(long, short) / 2.0)
            }
            Spot::Under { .. } => {
                // Beside the knee space, between the desk's legs, its front level with the desk's.
                let o = of?;
                let side = if self.rng.random_bool(0.5) { -1.0 } else { 1.0 };
                let legs = built::TABLE_LEG_IN_M + built::TABLE_LEG_M / 2.0 + 0.01;
                let local = Vec2::new(
                    side * (o.rect.half.x - half.x - legs),
                    o.rect.half.y - half.y - 0.02,
                );
                Rect::new(o.rect.world(local), o.rect.yaw, half)
            }
            Spot::On { .. } => {
                let o = of?;
                base = o.height_m;
                let back = -o.rect.half.y + half.y + 0.03;
                let z = if item.name == "monitor" {
                    (o.rect.half.y - 0.6).max(back)
                } else {
                    back
                };
                let x = if item.name == "lamp" {
                    -o.rect.half.x + half.x + 0.05
                } else {
                    0.0
                };
                Rect::new(o.rect.world(Vec2::new(x, z)), o.rect.yaw, half)
            }
            Spot::AtDoor => {
                let door = self
                    .room
                    .doors
                    .iter()
                    .find(|d| d.front)
                    .or(self.room.doors.first())?;
                let wall = self.room.walls[door.wall];
                let past = door
                    .leaf
                    .as_ref()
                    .filter(|l| l.into_room)
                    .map_or(0.02, |l| l.width_m + 0.07);
                let (wide, deep) = (size.x.max(size.z), size.x.min(size.z));
                let at = door.middle(&self.room.walls) + wall.inward() * (past + deep / 2.0);
                Rect::new(at, yaw_of(wall.inward()), Vec2::new(wide, deep) / 2.0)
            }
            Spot::Around { .. } => return None,
        };
        Some((rect, base, wall_gap))
    }

    fn place(&mut self, item: &Item, index: usize, k: usize) -> Option<usize> {
        let make = weighted(self.rng, &item.looks).clone();
        let of_name = match &item.place {
            Spot::Facing { of, .. }
            | Spot::FrontOf { of, .. }
            | Spot::Beside { of, .. }
            | Spot::Around { of }
            | Spot::Under { of }
            | Spot::On { of } => Some(of.clone()),
            _ => None,
        };
        let of = match &of_name {
            Some(name) => Some(*self.named(name).first()?),
            None => None,
        };
        if matches!(item.place, Spot::Around { .. }) {
            return self.chairs(item, &make, of?);
        }
        let of_piece = of.map(|i| self.room.furniture[i].clone());
        let (look, size, under, surfaces, class) = self.make(&make, item, of_piece.as_ref())?;
        let mat = matches!(look, Look::Mat { .. });
        let mut allowed: Vec<usize> = of.into_iter().collect();
        if let Some(o) = of
            && !matches!(item.place, Spot::Beside { .. } | Spot::Facing { .. })
        {
            let mates = self
                .group
                .iter()
                .enumerate()
                .filter(|(_, g)| **g == Some(o));
            allowed.extend(mates.map(|(i, _)| i));
            allowed.extend(self.group[o]);
        }
        if matches!(item.place, Spot::Under { .. }) && mat {
            for name in ["sofa", "armchair", "side table", "floor lamp"] {
                allowed.extend(self.named(name));
            }
        }
        for _ in 0..120 {
            let Some((rect, base, wall_gap)) = self.spot(item, k, size, mat, of_piece.as_ref())
            else {
                continue;
            };
            let fits = match (&item.place, &of_piece) {
                (Spot::On { .. }, Some(o)) => rect.corners().iter().all(|&c| o.rect.contains(c)),
                _ => {
                    let legs = if matches!(make, Make::OfficeChair) {
                        0.08f32.max(under)
                    } else {
                        under
                    };
                    self.fits_legged(&rect, base + size.y, base, &allowed, mat, legs)
                }
            };
            if !fits {
                continue;
            }
            let f = Furniture {
                name: item.name.clone(),
                class: class.clone(),
                look: look.clone(),
                rect,
                base_m: base,
                height_m: size.y,
                under_m: under,
                surfaces: surfaces.clone(),
                loose: matches!(make, Make::OfficeChair),
                wall_gap_m: wall_gap,
                partner: None,
            };
            let i = self.add(f, of, Some(index));
            if mat || base > 0.0 {
                return Some(i);
            }
            let extra = if item.name == "desk" { 0.9 } else { 0.0 };
            let depth = self.front_depth(i, extra);
            let bed = item.name == "bed";
            let swings = self.swings(i);
            let swing_free = swings.iter().all(|open| {
                open.corners()
                    .iter()
                    .all(|&p| self.room.floor.holds(p, -0.003))
                    && self.room.furniture.iter().enumerate().all(|(j, f)| {
                        j == i
                            || f.is_mat()
                            || f.loose
                            || f.base_m >= 1.0
                            || self.group[j] == Some(i)
                            || !f.rect.meets(open, -0.003)
                    })
            });
            if (depth > 0.0 && !self.front_fits(i, depth))
                || (bed && !self.bed_fits(i))
                || !swing_free
            {
                self.remove_last();
                continue;
            }
            if !self.paths_ok() {
                self.remove_last();
                // Only if this piece closes the way.
                if self.paths_ok() {
                    continue;
                }
                let f = Furniture {
                    name: item.name.clone(),
                    class: class.clone(),
                    look: look.clone(),
                    rect,
                    base_m: base,
                    height_m: size.y,
                    under_m: under,
                    surfaces: surfaces.clone(),
                    loose: matches!(make, Make::OfficeChair),
                    wall_gap_m: wall_gap,
                    partner: None,
                };
                self.add(f, of, Some(index));
            }
            for open in swings {
                self.keep.push((Keep::Rect(open), Some(i)));
            }
            if depth > 0.0 {
                let front = self.room.furniture[i].rect.front(depth);
                self.keep.push((Keep::Rect(front), Some(i)));
            }
            if bed {
                self.bed_keep(i);
            }
            if matches!(
                item.name.as_str(),
                "dining table" | "kitchen table" | "play table"
            ) {
                self.table_keep(i);
            }
            return Some(i);
        }
        None
    }

    /// Where along a wall a piece this wide goes: anywhere, in a corner, or against a piece
    /// that stands there already, so that gaps are either closed or wide enough for the robot
    /// (P5).
    fn along_wall(&mut self, w: usize, width: f32) -> f32 {
        let wall = self.room.walls[w];
        let (low, high) = (width / 2.0 + 0.005, wall.length() - width / 2.0 - 0.005);
        let mut spots = vec![low, high];
        let facing = yaw_of(wall.inward());
        for f in &self.room.furniture {
            let along_wall = (f.rect.yaw - facing).rem_euclid(TAU) < 0.01
                || (f.rect.yaw - facing).rem_euclid(TAU) > TAU - 0.01;
            if f.is_mat()
                || f.base_m >= 1.0
                || !along_wall
                || wall.distance(f.rect.world(Vec2::new(0.0, -f.rect.half.y))) > 0.1
            {
                continue;
            }
            let at = (f.rect.at - wall.from).dot(wall.along());
            spots.push(at - f.rect.half.x - 0.01 - width / 2.0);
            spots.push(at + f.rect.half.x + 0.01 + width / 2.0);
        }
        // Beside pieces on the walls across, touching or with room for the robot between.
        let robot = 2.0 * self.config.robot_radius_m + 0.06;
        for f in &self.room.furniture {
            if f.is_mat() || f.base_m >= 1.0 || wall.distance(f.rect.at) > 1.5 {
                continue;
            }
            let along: Vec<f32> = f
                .rect
                .corners()
                .iter()
                .map(|&c| (c - wall.from).dot(wall.along()))
                .collect();
            let (a, b) = along
                .iter()
                .fold((f32::INFINITY, f32::NEG_INFINITY), |(a, b), &x| {
                    (a.min(x), b.max(x))
                });
            for gap in [0.01, robot] {
                spots.push(a - gap - width / 2.0);
                spots.push(b + gap + width / 2.0);
            }
        }
        spots.retain(|&a| a >= low - 1e-4 && a <= high + 1e-4);
        if self.rng.random_bool(0.3) || spots.is_empty() {
            // Into the corner, or with room for the robot beside it (P5).
            let robot = 2.0 * self.config.robot_radius_m + 0.06;
            let a = between(self.rng, (low, high));
            if a - low < robot {
                low
            } else if high - a < robot {
                high
            } else {
                a
            }
        } else {
            *spots.choose(self.rng).expect("not empty")
        }
    }

    /// The first wall straight ahead: its index, where along it, and how far.
    fn wall_ahead(&self, from: Vec2, dir: Vec2) -> Option<(usize, f32, f32)> {
        let mut best: Option<(usize, f32, f32)> = None;
        for (i, wall) in self.room.walls.iter().enumerate() {
            let n = wall.inward();
            if -dir.dot(n) < 0.99 {
                continue;
            }
            let dist = (from - wall.from).dot(n) / -dir.dot(n);
            let along = (from + dir * dist - wall.from).dot(wall.along());
            if dist > 0.0
                && (0.0..=wall.length()).contains(&along)
                && best.is_none_or(|b| dist < b.2)
            {
                best = Some((i, along, dist));
            }
        }
        best
    }

    fn bed_sides(&self, i: usize) -> Vec<Rect> {
        let bed = self.room.furniture[i].rect;
        let r = self.config.robot_radius_m;
        let side = 0.6f32.max(2.0 * r + 0.1);
        let foot = 0.7f32.max(2.0 * r + 0.1);
        let double = bed.half.x * 2.0 > 1.3;
        let mut zones = vec![bed.front(foot)];
        for s in [-1.0f32, 1.0] {
            // From 0.5 m past the head, where the nightstand stands.
            let at = bed.world(Vec2::new(s * (bed.half.x + side / 2.0), 0.25));
            let rect = Rect::new(at, bed.yaw, Vec2::new(side / 2.0, bed.half.y - 0.25));
            if double || self.room.floor.to_wall(at) > side / 2.0 + 0.05 {
                zones.push(rect);
            }
        }
        zones
    }

    fn bed_fits(&self, i: usize) -> bool {
        let double = self.room.furniture[i].rect.half.x * 2.0 > 1.3;
        let clear =
            |z: &Rect| {
                z.samples(0.1)
                    .iter()
                    .all(|&p| self.room.floor.holds(p, 0.0))
                    && self.room.furniture.iter().enumerate().all(|(j, f)| {
                        j == i || f.is_mat() || f.base_m >= 1.0 || !f.rect.meets(z, 0.0)
                    })
            };
        // A single bed may have one long side against a wall.
        let needed = if double { 3 } else { 2 };
        self.bed_sides(i).iter().filter(|z| clear(z)).count() >= needed
    }

    fn bed_keep(&mut self, i: usize) {
        for zone in self.bed_sides(i) {
            if zone
                .samples(0.1)
                .iter()
                .all(|&p| self.room.floor.holds(p, 0.0))
            {
                self.keep.push((Keep::Rect(zone), Some(i)));
            }
        }
    }

    /// A table's sides with the room behind their chairs (C8).
    fn table_sides(&self, t: &Rect) -> Vec<(usize, Vec2, Rect)> {
        let mut sides = Vec::new();
        for (k, out) in [Vec2::Y, Vec2::NEG_Y, Vec2::X, Vec2::NEG_X]
            .into_iter()
            .enumerate()
        {
            let edge = if k < 2 { t.half.y } else { t.half.x };
            let width = if k < 2 { t.half.x } else { t.half.y };
            let half = if k < 2 {
                Vec2::new(width, 0.405)
            } else {
                Vec2::new(0.405, width)
            };
            let rect = Rect::new(t.world(out * (edge + 0.405)), t.yaw, half);
            if rect
                .samples(0.1)
                .iter()
                .all(|&p| self.room.floor.holds(p, 0.0))
            {
                sides.push((k, out, rect));
            }
        }
        sides
    }

    fn table_keep(&mut self, i: usize) {
        let t = self.room.furniture[i].rect;
        for (_, _, rect) in self.table_sides(&t) {
            self.keep.push((Keep::Rect(rect), Some(i)));
        }
    }

    /// Chairs around a table, on each side with room behind, 0.6 of edge per seat (F8).
    fn chairs(&mut self, item: &Item, make: &Make, table: usize) -> Option<usize> {
        let Make::Object(ids) = make else { return None };
        let chair = self.objects.find(ids.choose(self.rng)?)?;
        let size = self.objects.all[chair].size();
        let t = self.room.furniture[table].rect;
        let mut first = None;
        for (k, out, behind) in self.table_sides(&t) {
            let blocked = (0..self.room.furniture.len()).any(|j| {
                let f = &self.room.furniture[j];
                j != table
                    && !f.is_mat()
                    && f.base_m < 1.0
                    && self.group[j] != Some(table)
                    && f.rect.meets(&behind, 0.0)
            }) || self.room.wall_space.is_some_and(|w| w.meets(&behind, 0.0));
            if blocked {
                continue;
            }
            let edge = if k < 2 { t.half.y } else { t.half.x };
            let length = 2.0 * if k < 2 { t.half.x } else { t.half.y };
            let seats = (length / 0.6).floor().max(1.0) as usize;
            for s in 0..seats {
                let lateral = -length / 2.0 + length * (s as f32 + 0.5) / seats as f32;
                let local = if k < 2 {
                    Vec2::new(lateral, 0.0)
                } else {
                    Vec2::new(0.0, lateral)
                };
                let tuck = self.rng.random_range(0.0..0.15);
                let at = t.world(local + out * (edge + size.z / 2.0 - tuck));
                let rect = Rect::new(at, yaw_of(turn(t.yaw, -out)), size.xz() / 2.0);
                if !rect
                    .corners()
                    .iter()
                    .all(|&p| self.room.floor.holds(p, 0.0))
                {
                    continue;
                }
                let f = Furniture {
                    name: item.name.clone(),
                    class: self.objects.all[chair].spec.class.clone(),
                    look: Look::Object(chair),
                    rect,
                    base_m: 0.0,
                    height_m: size.y,
                    under_m: 0.0,
                    surfaces: Vec::new(),
                    loose: true,
                    wall_gap_m: None,
                    partner: None,
                };
                first.get_or_insert(self.add(f, Some(table), None));
            }
        }
        first
    }

    /// Homes from the furniture that is one.
    fn homes(&mut self) {
        let band = self.config.reach_band_m;
        let push = self.config.push_n;
        for f in &mut self.room.furniture {
            let base = f.base_m;
            if let Look::Built(built) = &mut f.look {
                // Handles out of reach, or too stiff, can't be used.
                for m in &mut built.moving {
                    let y = base + m.handle_at(0.0).y;
                    m.reachable = y >= band.0 && y <= band.1 + 0.25 && m.force_n <= push;
                }
            }
        }
        for i in 0..self.room.furniture.len() {
            let f = self.room.furniture[i].clone();
            let mut names: Vec<String> = self.items[i]
                .map(|k| self.recipe.furniture[k].homes.clone())
                .unwrap_or_default();
            match f.name.as_str() {
                "sink" => names.push("sink".into()),
                "dishwasher" => names.push("dishwasher".into()),
                "fridge" => names.push("fridge".into()),
                "counter" => names.extend(["counter".into(), "cupboard".into(), "drawer".into()]),
                _ => {}
            }
            for name in names {
                if let Look::Object(o) = f.look {
                    self.object_home(i, o, &name);
                    continue;
                }
                for (s, surface) in f.surfaces.iter().enumerate() {
                    if !home_surface(&name, surface) {
                        continue;
                    }
                    let (mut at, mut half, yaw) = f.surface(s);
                    if name == "bed head" {
                        let head = f
                            .rect
                            .world(Vec2::new(0.0, surface.at.z - surface.half.y + 0.25));
                        at = Vec3::new(head.x, at.y, head.y);
                        half = Vec2::new(surface.half.x, 0.25);
                    }
                    let container = matches!(
                        name.as_str(),
                        "toy box"
                            | "laundry basket"
                            | "toy bin"
                            | "sink"
                            | "dishwasher"
                            | "drawer"
                            | "umbrella stand"
                    );
                    let opening = if container {
                        at.y + surface.clear_m.min(0.6)
                    } else {
                        at.y
                    };
                    let usable = surface
                        .behind
                        .is_none_or(|m| f.built().is_some_and(|b| b.moving[m].reachable));
                    let reachable = opening >= band.0 && opening <= band.1 + 0.001 && usable;
                    let volume = container.then_some(4.0 * half.x * half.y * surface.clear_m);
                    self.room.homes.push(Home {
                        name: name.clone(),
                        on: Some((i, s)),
                        at,
                        half,
                        yaw,
                        volume_m3: volume,
                        reachable,
                    });
                }
            }
        }
    }

    /// A downloaded piece as a home: the inside of a basket, or the seat of a sofa.
    fn object_home(&mut self, i: usize, o: usize, name: &str) {
        let f = &self.room.furniture[i];
        let object = &self.objects.all[o];
        let size = object.size();
        let band = self.config.reach_band_m;
        let container = matches!(name, "waste basket" | "toy bin" | "laundry basket");
        let (at, half, volume) = if container {
            let rim = Vec3::new(f.rect.at.x, f.base_m + size.y, f.rect.at.y);
            (rim, f.rect.half - 0.02, Some(size.element_product() * 0.7))
        } else {
            let seat = seat_height(object, &f.rect).unwrap_or(size.y);
            let front = f.rect.world(Vec2::new(0.0, 0.1 * f.rect.half.y));
            (
                Vec3::new(front.x, f.base_m + seat, front.y),
                f.rect.half * Vec2::new(0.7, 0.4),
                None,
            )
        };
        let reachable = at.y >= band.0 && at.y <= band.1;
        let home = Home {
            name: name.into(),
            on: Some((i, usize::MAX)),
            at,
            half,
            yaw: f.rect.yaw,
            volume_m3: volume,
            reachable,
        };
        self.room.homes.push(home);
    }

    /// Chairs pulled out, doors and drawers ajar, as messy as the room is.
    fn furniture_state(&mut self) {
        let level = self.room.mess;
        if level == 0 {
            return;
        }
        let pulled = if level == 1 { 0.5 } else { 0.8 };
        for i in 0..self.room.furniture.len() {
            if !self.room.furniture[i].loose || !self.rng.random_bool(pulled) {
                continue;
            }
            let f = self.room.furniture[i].clone();
            let back = turn(f.rect.yaw, -Vec2::Y);
            let (out, yaw) = if f.name == "desk chair" {
                (
                    self.rng.random_range(0.3..0.6),
                    self.rng.random_range(-0.78..0.78),
                )
            } else {
                (
                    self.rng.random_range(0.2..0.45),
                    self.rng.random_range(-0.35..0.35),
                )
            };
            let rect = Rect::new(f.rect.at + back * out, f.rect.yaw + yaw, f.rect.half);
            let others_ok = self.room.furniture.iter().enumerate().all(|(j, o)| {
                j == i
                    || o.is_mat()
                    || o.base_m >= 1.0
                    || Some(j) == self.group[i]
                    || !o.rect.meets(&rect, 0.02)
            });
            let keep_ok = self
                .keep
                .iter()
                .all(|(k, owner)| owner.is_some() || !k.meets(&rect));
            let inside = rect
                .corners()
                .iter()
                .all(|&p| self.room.floor.holds(p, 0.02));
            if others_ok && keep_ok && inside {
                self.room.furniture[i].rect = rect;
            }
        }
        let n = if level == 1 {
            self.rng.random_range(0..=1)
        } else {
            self.rng.random_range(1..=3)
        };
        let mut parts: Vec<(usize, usize)> = Vec::new();
        for (i, f) in self.room.furniture.iter().enumerate() {
            if let Some(b) = f.built() {
                let usable = b.moving.iter().enumerate().filter(|(_, m)| m.reachable);
                parts.extend(usable.map(|(k, _)| (i, k)));
            }
        }
        for _ in 0..n {
            if parts.is_empty() {
                break;
            }
            let (i, k) = parts.swap_remove(self.rng.random_range(0..parts.len()));
            let part = self.room.furniture[i].built().expect("built").moving[k].clone();
            let by = match part.motion {
                Motion::Slide { .. } => self.rng.random_range(0.05f32..0.30).min(part.limits.1),
                Motion::Hinge { .. } if self.rng.random_bool(0.6) => self
                    .rng
                    .random_range(5f32..30.0)
                    .to_radians()
                    .min(part.limits.1),
                Motion::Hinge { .. } => part.limits.1 * 0.97,
            };
            // Free standing, a piece left wide open would tip and rock on its front edge for good.
            let by = if crate::show::anchored(&self.room, i) {
                by
            } else {
                by.min(part.limits.1 * 0.4)
            };
            self.room.open.push(Opened {
                furniture: Some(i),
                part: k,
                by,
            });
        }
        for d in 0..self.room.doors.len() {
            let Some(leaf) = &self.room.doors[d].leaf else {
                continue;
            };
            if leaf.into_room && self.rng.random_bool(0.5) {
                let by = if self.rng.random_bool(0.5) {
                    leaf.open_rad * 0.98
                } else {
                    self.rng.random_range(0.15..0.5)
                };
                self.room.open.push(Opened {
                    furniture: None,
                    part: d,
                    by,
                });
            }
        }
    }

    /// Homes of this name that the robot reaches.
    fn homes_named(&self, name: &str) -> Vec<usize> {
        let homes = &self.room.homes;
        (0..homes.len())
            .filter(|&h| homes[h].name == name && homes[h].reachable)
            .collect()
    }

    fn decor(&mut self) -> Option<()> {
        for decor in self.recipe.decor.clone() {
            if !self.rng.random_bool(f64::from(decor.p.clamp(0.0, 1.0))) {
                continue;
            }
            let mut homes = self.homes_named(&decor.home);
            if homes.is_empty() {
                let all = &self.room.homes;
                homes = (0..all.len())
                    .filter(|&h| all[h].name == decor.home)
                    .collect();
            }
            if homes.is_empty() {
                continue;
            }
            for _ in 0..count(self.rng, decor.n) {
                let object = self.objects.find(decor.things.choose(self.rng)?)?;
                let home = *homes.choose(self.rng)?;
                self.put_at_home(object, home);
            }
        }
        Some(())
    }

    /// A thing where it belongs, upright.
    fn put_at_home(&mut self, object: usize, home: usize) {
        let h = self.room.homes[home].clone();
        let Some((f, s)) = h.on.filter(|o| o.1 != usize::MAX) else {
            return;
        };
        let item = self.objects.all[object].spec.class.clone();
        for _ in 0..15 {
            let Some(pose) = self.pose_on(object, f, s, Lying::Upright, 0.03, Some(&h)) else {
                continue;
            };
            if let Some(thing) = self.thing(
                object,
                &item,
                pose,
                Support::Furniture(f, s),
                Lying::Upright,
                home,
                false,
            ) {
                self.room.things.push(thing);
                return;
            }
        }
    }

    /// A pose on a surface of a piece, the thing's middle at least `margin` inside the edge.
    #[allow(clippy::too_many_arguments)]
    fn pose_on(
        &mut self,
        object: usize,
        f: usize,
        s: usize,
        lying: Lying,
        margin: f32,
        within: Option<&Home>,
    ) -> Option<Transform> {
        let piece = &self.room.furniture[f];
        let surface = piece.surfaces.get(s)?;
        let yaw = self.rng.random_range(0.0..TAU);
        let (rotation, low, high) = turned_bounds(self.objects, object, lying, yaw);
        if high.y - low.y > surface.clear_m {
            return None;
        }
        let half = (high - low).xz() / 2.0;
        let (middle, area) = match within {
            Some(h) => (piece.rect.local(h.at.xz()), h.half),
            None => (surface.at.xz(), surface.half),
        };
        // Its whole footprint on the surface, and its middle `margin` from the edge.
        let room = (area - half.max(Vec2::splat(margin))).max(Vec2::ZERO);
        if (area - margin).min_element() <= 0.0 || (half - area).max_element() > 0.0 {
            return None;
        }
        let local = middle
            + Vec2::new(
                self.rng.random_range(-1.0..=1.0) * room.x,
                self.rng.random_range(-1.0..=1.0) * room.y,
            );
        let at = piece.rect.world(local);
        let y = piece.base_m + surface.at.y - low.y + 0.002;
        let turned = Quat::from_rotation_y(yaw) * rotation;
        let center = turned * Vec3::ZERO;
        Some(Transform::from_xyz(at.x - center.x, y, at.y - center.z).with_rotation(turned))
    }

    /// The thing, if it doesn't overlap another on the same support.
    #[allow(clippy::too_many_arguments)]
    fn thing(
        &self,
        object: usize,
        item: &str,
        pose: Transform,
        on: Support,
        lying: Lying,
        belongs: usize,
        mess: bool,
    ) -> Option<Thing> {
        let rect = footprint(self.objects, object, &pose);
        let floor = |s: &Support| matches!(s, Support::Floor | Support::Rug(_));
        let same = |t: &Support| *t == on || (floor(&on) && floor(t));
        // Pieces that stand on the same furniture, such as a TV on its bench.
        let standing = |g: &Furniture| matches!(on, Support::Furniture(f, _) if g.partner == Some(f) && g.base_m > 0.0);
        let clash = self
            .room
            .things
            .iter()
            .any(|t| same(&t.on) && t.rect.meets(&rect, 0.005))
            || self
                .room
                .garments
                .iter()
                .any(|g| same(&g.on) && g.rect.meets(&rect, CLOTH_SPREAD_M))
            || self
                .room
                .furniture
                .iter()
                .any(|g| standing(g) && g.rect.meets(&rect, 0.01));
        (!clash).then(|| Thing {
            object,
            item: item.into(),
            pose,
            on,
            lying,
            rect,
            belongs,
            mess,
            stacked_on: None,
        })
    }

    /// A pile: the thing on top of one of its kind on a surface, if one is there with room above.
    fn on_pile(&mut self, object: usize, item: &str, most: u8, home: usize) -> Option<Thing> {
        let things = &self.room.things;
        let tops: Vec<usize> = (0..things.len())
            .filter(|&t| {
                things[t].item == item
                    && things[t].lying == Lying::Upright
                    && matches!(things[t].on, Support::Furniture(_, s) if s != usize::MAX)
                    && things.iter().all(|u| u.stacked_on != Some(t))
            })
            .collect();
        let &top = tops.choose(self.rng)?;
        let below = self.room.things[top].clone();
        let mut height = 1;
        let mut t = top;
        while let Some(b) = self.room.things[t].stacked_on {
            height += 1;
            t = b;
        }
        let size = self.objects.all[object].size();
        let under = self.objects.all[below.object].size();
        if height >= most as usize || size.xz().max_element() > under.xz().max_element() + 0.01 {
            return None;
        }
        let Support::Furniture(f, s) = below.on else {
            return None;
        };
        let surface = self.room.furniture[f].surfaces[s].clone();
        let yaw = self.rng.random_range(0.0..TAU);
        let (_, _, below_high) = turned_bounds(self.objects, below.object, below.lying, 0.0);
        let (rotation, low, high) = turned_bounds(self.objects, object, Lying::Upright, yaw);
        let bottom = below.pose.translation.y + below_high.y;
        let surface_y = self.room.furniture[f].base_m + surface.at.y;
        if bottom + high.y - low.y > surface_y + surface.clear_m {
            return None;
        }
        let turned = Quat::from_rotation_y(yaw) * rotation;
        let (lo, hi) = self.objects.all[object].mesh.bounds();
        let middle = turned * ((lo + hi) / 2.0);
        let at = below.rect.at - middle.xz();
        let pose = Transform::from_xyz(at.x, bottom - low.y + 0.002, at.y).with_rotation(turned);
        let rect = footprint(self.objects, object, &pose);
        Some(Thing {
            object,
            item: item.into(),
            pose,
            on: below.on,
            lying: Lying::Upright,
            rect,
            belongs: home,
            mess: true,
            stacked_on: Some(top),
        })
    }

    /// A home for a thing of this size: drawn by the shares, among those that the robot reaches,
    /// that it fits through (M5) and that have room left (M6).
    fn home_for(&mut self, homes: &[(f32, String)], size: Vec3, volume: f32) -> Option<usize> {
        let mut choices: Vec<(f32, usize)> = Vec::new();
        for (share, name) in homes {
            let mut found = self.homes_named(name);
            if name == "to the kitchen" && found.is_empty() {
                found.extend(self.tray());
            }
            for h in found {
                let home = &self.room.homes[h];
                if !home.takes(size) {
                    continue;
                }
                if let Some(capacity) = home.volume_m3 {
                    let used = used_volume(&self.room, self.objects, h);
                    if used + volume > 0.6 * capacity {
                        continue;
                    }
                }
                choices.push((*share, h));
            }
        }
        if choices.is_empty() {
            return None;
        }
        Some(*weighted(self.rng, &choices))
    }

    /// A tray by the door for what goes to the kitchen, put there the first time it is needed.
    fn tray(&mut self) -> Option<usize> {
        if let Some(h) = self
            .room
            .homes
            .iter()
            .position(|h| h.name == "to the kitchen")
        {
            return Some(h);
        }
        let tray = self.objects.find("tray")?;
        let door = self.room.doors[0].clone();
        let wall = self.room.walls[door.wall];
        let size = self.objects.all[tray].size();
        for _ in 0..100 {
            let side = if self.rng.random_bool(0.5) { 1.0 } else { -1.0 };
            let at = door.middle(&self.room.walls)
                + wall.along() * side * self.rng.random_range(0.75..2.5)
                + wall.inward() * (size.z / 2.0 + self.rng.random_range(0.05..1.0));
            let pose = Transform::from_xyz(at.x, 0.002, at.y)
                .with_rotation(Quat::from_rotation_y(yaw_of(wall.inward())));
            let rect = footprint(self.objects, tray, &pose);
            if !self.floor_ok(&rect, 0.06) || !self.reachable(&rect) {
                continue;
            }
            let home = self.room.homes.len();
            let thing = self.thing(
                tray,
                "to-kitchen tray",
                pose,
                Support::Floor,
                Lying::Upright,
                home,
                false,
            )?;
            if !self.leaves_way(thing) {
                continue;
            }
            self.room.homes.push(Home {
                name: "to the kitchen".into(),
                on: None,
                at: Vec3::new(at.x, 0.01, at.y),
                half: size.xz() / 2.0 - 0.02,
                yaw: rect.yaw,
                volume_m3: Some(0.03),
                reachable: true,
            });
            let thing = self.thing(
                tray,
                "to-kitchen tray",
                pose,
                Support::Floor,
                Lying::Upright,
                home,
                false,
            )?;
            self.room.things.push(thing);
            return Some(home);
        }
        None
    }

    /// Whether a thing `height` high may lie on the floor there (M1, M4).
    fn floor_ok(&self, rect: &Rect, height: f32) -> bool {
        let walls = &self.room.walls;
        // The inner corner of an L can reach into a rectangle whose corners are all on the floor.
        let on_floor = rect
            .corners()
            .iter()
            .all(|&p| self.room.floor.holds(p, 0.0))
            && self.room.floor.corners().iter().all(|&c| !rect.contains(c));
        let points: Vec<Vec2> = rect.corners().into_iter().chain([rect.at]).collect();
        let doors = self.room.doors.iter().all(|d| {
            let frame = Wall {
                from: walls[d.wall].at(d.along_m - d.width_m / 2.0),
                to: walls[d.wall].at(d.along_m + d.width_m / 2.0),
            };
            points.iter().all(|&p| frame.distance(p) >= 0.6)
                && !d.front(walls).meets(rect, -0.003)
                && d.sweep(walls).is_none_or(|s| !s.meets(rect))
        });
        let furniture = self.room.furniture.iter().all(|f| {
            let under = f.under_m > height + 0.03 && f.feet().iter().all(|l| !l.meets(rect, 0.005));
            f.is_mat() || f.base_m >= 0.5 || under || !f.rect.meets(rect, 0.005)
        });
        let radiators = self
            .room
            .radiators
            .iter()
            .all(|(r, _, _)| !r.meets(rect, 0.01));
        let fronts = self
            .room
            .opened_fronts()
            .iter()
            .all(|r| !r.meets(rect, 0.01));
        let kept = self.room.wall_space.is_none_or(|w| !w.meets(rect, 0.01));
        on_floor && doors && furniture && radiators && fronts && kept
    }

    /// How far the floor goes on behind a piece.
    fn behind(&self, rect: &Rect) -> f32 {
        let back = rect.world(Vec2::new(0.0, -rect.half.y));
        let out = turn(rect.yaw, Vec2::NEG_Y);
        (1..=150)
            .map(|k| k as f32 * 0.01)
            .find(|&d| !self.room.floor.holds(back + out * d, 0.0))
            .unwrap_or(1.5)
    }

    /// Whether a path as wide as a person leads from the first door to every other door and
    /// near every front that opens, and the robot to the front itself (rule P1).
    fn paths_ok(&self) -> bool {
        let room = &self.room;
        let r = self.config.robot_radius_m;
        let width = 0.8f32.max(2.0 * r + 0.2);
        let steps = door_steps(room, &room.doors[0], width / 2.0);
        let path = Reached::new(room, &steps, |p| {
            room.floor.holds(p, width / 2.0) && room.clear_of_furniture(p, width / 2.0)
        });
        let steps = door_steps(room, &room.doors[0], r);
        let robot = Reached::new(room, &steps, |p| {
            room.floor.holds(p, r) && room.clear_of_furniture(p, r)
        });
        let fronts = room.furniture.iter().filter(|f| {
            !f.is_mat()
                && f.base_m == 0.0
                && !f.loose
                && f.built().is_some_and(|b| !b.moving.is_empty())
        });
        let reach = self.config.reach_m;
        fronts.map(|f| f.rect.front(0.02)).all(|front| {
            path.near(width / 2.0 + 0.6, |p| front.distance(p))
                && robot.near(r + reach, |p| front.distance(p))
        }) && room.doors.iter().skip(1).all(|door| {
            door_steps(room, door, r)
                .iter()
                .any(|s| path.near(width / 2.0 + 0.3, |p| p.distance(*s)))
        })
    }

    /// Places the robot reaches past what lies on the floor.
    fn reach_now(&self) -> Reached {
        let radius = self.config.robot_radius_m;
        let steps = door_steps(&self.room, &self.room.doors[0], radius);
        Reached::new(&self.room, &steps, |p| self.room.is_free(p, radius))
    }

    /// Whether a thing on the floor leaves the robot every place it had, but those beside the
    /// thing itself, and keeps fronts that open free (rule P2). If so, the robot's reach is
    /// updated with it there.
    fn leaves_way(&mut self, thing: Thing) -> bool {
        let radius = self.config.robot_radius_m;
        let fronts = self.keep.iter().any(|(k, o)| {
            o.is_some_and(|o| {
                self.room.furniture[o]
                    .built()
                    .is_some_and(|b| !b.moving.is_empty())
            }) && k.meets(&thing.rect)
        });
        if fronts {
            return false;
        }
        let before = self.reach_now();
        self.room.things.push(thing);
        let after = self.reach_now();
        let rect = self.room.things.last().expect("pushed").rect;
        let reach = radius + self.config.reach_m;
        let targets: Vec<Rect> = self
            .room
            .things
            .iter()
            .map(|t| t.rect)
            .chain(
                self.room
                    .homes
                    .iter()
                    .map(|h| Rect::new(h.at.xz(), h.yaw, h.half)),
            )
            .collect();
        let kept = before.kept_in(&after, |p| rect.distance(p) <= radius + 0.08)
            && targets.iter().all(|t| {
                !before.near(reach, |p| t.distance(p)) || after.near(reach, |p| t.distance(p))
            });
        self.room.things.pop();
        if kept {
            self.reached = Some(after);
        }
        kept
    }

    /// Whether the robot can get within reach of it.
    fn reachable(&self, rect: &Rect) -> bool {
        let reach = self.config.robot_radius_m + self.config.reach_m;
        self.reached
            .as_ref()
            .is_some_and(|r| r.near(reach, |p| rect.distance(p)))
    }

    fn mess(&mut self) -> Option<()> {
        let level = self.room.mess;
        if level == 0 {
            return Some(());
        }
        for mut mess in self.recipe.mess.clone() {
            if !self.rng.random_bool(f64::from(mess.p.clamp(0.0, 1.0))) {
                continue;
            }
            // Where its furniture or its home isn't in the room, it isn't either.
            mess.lies.retain(|(_, lies)| self.can_lie(lies));
            let homeless = mess.homes.iter().all(|(_, name)| {
                name != "to the kitchen" && self.room.homes.iter().all(|h| &h.name != name)
            });
            if mess.lies.is_empty() || homeless {
                continue;
            }
            let n = mess_count(self.rng, level, mess.count);
            let mut cluster: Option<(Vec2, usize)> = None;
            let mut last: Option<Vec2> = None;
            let mut misses = 0;
            for k in 0..n {
                if !mess.garments.is_empty() {
                    if self.room.garments.len() >= self.config.garments {
                        break;
                    }
                    let kind = *mess.garments.choose(self.rng)?;
                    self.garment(&mess, kind)?;
                    continue;
                }
                let object = self.objects.find(mess.things.choose(self.rng)?)?;
                let size = self.objects.all[object].size();
                // Homes full: fewer of them.
                let stowed = stowed_volume(self.objects, object);
                let Some(home) = self.home_for(&mess.homes, size, stowed) else {
                    break;
                };
                let mut done = false;
                if let Some((p, most)) = mess.stacks
                    && self.rng.random_bool(f64::from(p))
                    && let Some(thing) = self.on_pile(object, &mess.item, most, home)
                {
                    self.room.things.push(thing);
                    misses = 0;
                    continue;
                }
                for try_ in 0..40 {
                    let tipped = self.rng.random_bool(f64::from(mess.tipped));
                    let lying = if tipped {
                        Lying::Tipped
                    } else {
                        Lying::Upright
                    };
                    // Things that would fall over lie the other way.
                    let lying = steady(self.objects, object, lying);
                    let lies = weighted(self.rng, &mess.lies).clone();
                    let mut near = None;
                    if try_ == 20 {
                        cluster = None;
                    }
                    if let (Some((_, spacing)), Some((at, left))) = (&mess.clusters, cluster)
                        && left > 0
                    {
                        let away = Vec2::from_angle(self.rng.random_range(0.0..TAU))
                            * (between(self.rng, *spacing) + size.xz().length() * 0.6);
                        near = Some(at + away);
                    }
                    if let (Some(d), Some(at), true) = (mess.pairs, last, k % 2 == 1 && try_ < 20) {
                        let away = Vec2::from_angle(self.rng.random_range(0.0..TAU))
                            * self.rng.random_range(0.05..d);
                        near = Some(at + away);
                    }
                    let Some((pose, on)) = self.where_lies(object, &lies, lying, near) else {
                        continue;
                    };
                    let Some(thing) = self.thing(object, &mess.item, pose, on, lying, home, true)
                    else {
                        continue;
                    };
                    if !self.reachable(&thing.rect) {
                        continue;
                    }
                    if matches!(on, Support::Floor | Support::Rug(_))
                        && !self.leaves_way(thing.clone())
                    {
                        continue;
                    }
                    if matches!(on, Support::Floor | Support::Rug(_)) {
                        last = Some(thing.rect.at);
                        if let Some(((low, high), _)) = mess.clusters {
                            cluster = match cluster {
                                Some((at, left)) if left > 0 => Some((at, left - 1)),
                                _ => Some((
                                    thing.rect.at,
                                    self.rng.random_range(low..=high) as usize,
                                )),
                            };
                        }
                    }
                    self.room.things.push(thing);
                    done = true;
                    break;
                }
                // Surfaces full: fewer of them.
                misses = if done { 0 } else { misses + 1 };
                if misses == 3 {
                    break;
                }
            }
        }
        if level == 3 {
            self.knock_over();
        }
        Some(())
    }

    fn can_lie(&self, lies: &Lies) -> bool {
        match lies {
            Lies::On(name) | Lies::Near(name, _) => !self.named(name).is_empty(),
            Lies::Rug => self.room.furniture.iter().any(|f| f.is_mat()),
            Lies::ChairBack => self.room.furniture.iter().any(|f| f.class == "chair"),
            Lies::NearDoor(_) | Lies::Floor => true,
        }
    }

    /// A thing or two knocked over in a very messy room.
    fn knock_over(&mut self) {
        let upright: Vec<usize> = (0..self.room.things.len())
            .filter(|&t| {
                let things = &self.room.things;
                things[t].mess
                    && things[t].lying == Lying::Upright
                    && things[t].stacked_on.is_none()
                    && things.iter().all(|u| u.stacked_on != Some(t))
            })
            .collect();
        for _ in 0..self.rng.random_range(1..=2) {
            let Some(&t) = upright.choose(self.rng) else {
                return;
            };
            let thing = self.room.things[t].clone();
            let yaw = self.rng.random_range(0.0..TAU);
            let (rotation, low, high) =
                turned_bounds(self.objects, thing.object, Lying::Tipped, yaw);
            let (_, up_low, _) = turned_bounds(self.objects, thing.object, Lying::Upright, 0.0);
            let surface = thing.pose.translation.y + up_low.y;
            let at = thing.pose.translation;
            let pose = Transform::from_xyz(at.x, surface - low.y + 0.002, at.z)
                .with_rotation(Quat::from_rotation_y(yaw) * rotation);
            let rect = footprint(self.objects, thing.object, &pose);
            let others = self
                .room
                .things
                .iter()
                .enumerate()
                .all(|(o, x)| o == t || x.on != thing.on || !x.rect.meets(&rect, 0.005));
            let fine = match thing.on {
                Support::Furniture(f, s) => {
                    s != usize::MAX && surface_holds(&self.room.furniture[f], s, &rect, 0.0)
                }
                _ => self.floor_ok(&rect, high.y - low.y),
            };
            if others && fine {
                let thing = &mut self.room.things[t];
                (thing.pose, thing.rect, thing.lying) = (pose, rect, Lying::Tipped);
            }
        }
    }

    /// A pose where a thing lies, on a surface or the floor, and what holds it.
    fn where_lies(
        &mut self,
        object: usize,
        lies: &Lies,
        lying: Lying,
        near: Option<Vec2>,
    ) -> Option<(Transform, Support)> {
        let yaw = self.rng.random_range(0.0..TAU);
        let (rotation, low, high) = turned_bounds(self.objects, object, lying, yaw);
        let turned = Quat::from_rotation_y(yaw) * rotation;
        let height = high.y - low.y;
        let on_floor = |this: &Self, at: Vec2| -> Option<(Transform, Support)> {
            let rug = this
                .room
                .furniture
                .iter()
                .position(|f| f.is_mat() && f.rect.contains(at));
            let (y, on) = match rug.map(|r| (r, &this.room.furniture[r].look)) {
                Some((r, Look::Mat { thickness_m, .. })) => (*thickness_m, Support::Rug(r)),
                _ => (0.0, Support::Floor),
            };
            let pose = Transform::from_xyz(at.x, y - low.y + 0.002, at.y).with_rotation(turned);
            let rect = footprint(this.objects, object, &pose);
            let tall = height.max(this.objects.all[object].size().y);
            // Wholly on its rug or off every rug, not in a rug's edge.
            let mats = this.room.furniture.iter().enumerate().all(|(i, f)| {
                !f.is_mat()
                    || if rug == Some(i) {
                        rect.corners().iter().all(|&c| f.rect.contains(c))
                    } else {
                        !f.rect.meets(&rect, 0.0)
                    }
            });
            (mats && this.floor_ok(&rect, tall)).then_some((pose, on))
        };
        if let Some(at) = near {
            return on_floor(self, at);
        }
        match lies {
            Lies::On(name) => {
                let f = *self.named(name).choose(self.rng)?;
                if let Look::Object(o) = self.room.furniture[f].look {
                    return self.on_object(f, o, object, turned, low, high);
                }
                let piece = &self.room.furniture[f];
                let surfaces: Vec<usize> = (0..piece.surfaces.len())
                    .filter(|&s| {
                        piece.surfaces[s].behind.is_none() && piece.surfaces[s].name != "sink"
                    })
                    .collect();
                let s = *surfaces.choose(self.rng)?;
                // A tenth of them near falling (M3).
                let margin = if self.rng.random_bool(0.1) {
                    self.rng.random_range(0.0..0.03)
                } else {
                    0.03
                };
                let pose = self.pose_on(object, f, s, lying, margin, None)?;
                Some((pose, Support::Furniture(f, s)))
            }
            Lies::Near(name, distance) => {
                let f = *self.named(name).choose(self.rng)?;
                let r = self.room.furniture[f].rect.grown(*distance);
                let local = Vec2::new(
                    self.rng.random_range(-1.0..1.0),
                    self.rng.random_range(-1.0..1.0),
                ) * r.half;
                on_floor(self, r.world(local))
            }
            Lies::NearDoor(distance) => {
                let door = self
                    .room
                    .doors
                    .iter()
                    .find(|d| d.front)
                    .unwrap_or(&self.room.doors[0]);
                let wall = self.room.walls[door.wall];
                let middle = door.middle(&self.room.walls);
                // Beside the free area in front of the door (C4), or past it.
                let beside = door.width_m / 2.0 + 0.2;
                let (inward, along) = if self.rng.random_bool(0.6) {
                    let side = if self.rng.random_bool(0.5) { 1.0 } else { -1.0 };
                    (
                        self.rng.random_range(0.1..distance.max(0.7)),
                        side * self.rng.random_range(beside..beside + 0.8),
                    )
                } else {
                    (
                        self.rng.random_range(1.0..distance.max(1.0) + 0.4),
                        self.rng.random_range(-0.8..0.8),
                    )
                };
                let at = middle + wall.inward() * inward + wall.along() * along;
                on_floor(self, at)
            }
            Lies::Floor | Lies::Rug => {
                let rugs: Vec<usize> = (0..self.room.furniture.len())
                    .filter(|&f| self.room.furniture[f].is_mat())
                    .collect();
                let at = if matches!(lies, Lies::Rug) && !rugs.is_empty() {
                    let r = self.room.furniture[*rugs.choose(self.rng)?].rect;
                    r.world(
                        Vec2::new(
                            self.rng.random_range(-0.9..0.9),
                            self.rng.random_range(-0.9..0.9),
                        ) * r.half,
                    )
                } else {
                    let s = self.room.floor.size / 2.0;
                    Vec2::new(
                        self.rng.random_range(-s.x..s.x),
                        self.rng.random_range(-s.y..s.y),
                    )
                };
                on_floor(self, at)
            }
            Lies::ChairBack => None,
        }
    }

    /// A thing on the seat of a downloaded sofa or chair, as its shape says.
    fn on_object(
        &mut self,
        f: usize,
        o: usize,
        object: usize,
        turned: Quat,
        low: Vec3,
        high: Vec3,
    ) -> Option<(Transform, Support)> {
        let piece = &self.room.furniture[f];
        let half_room = piece.rect.half * Vec2::new(0.7, 0.4);
        let local = Vec2::new(
            self.rng.random_range(-1.0..1.0) * half_room.x,
            0.1 * piece.rect.half.y + self.rng.random_range(-1.0..1.0) * half_room.y,
        );
        let at = piece.rect.world(local);
        let half = (high - low).xz() / 2.0;
        let shape = &self.objects.all[o];
        let mut highest: f32 = 0.0;
        for (dx, dz) in [
            (0.0, 0.0),
            (-1.0, -1.0),
            (1.0, -1.0),
            (-1.0, 1.0),
            (1.0, 1.0),
        ] {
            let p = piece.rect.local(at + Vec2::new(dx * half.x, dz * half.y));
            highest = highest.max(shape.top.height(p)?);
        }
        let seat = seat_height(shape, &piece.rect)?;
        if (highest - seat).abs() > 0.06 {
            return None;
        }
        let pose = Transform::from_xyz(at.x, piece.base_m + highest - low.y + 0.005, at.y)
            .with_rotation(turned);
        let _ = object;
        Some((pose, Support::Furniture(f, usize::MAX)))
    }

    fn garment(&mut self, mess: &Mess, kind: GarmentKind) -> Option<()> {
        let (size, mass) = garment_size(kind);
        let Some(home) = self.home_for(
            &mess.homes,
            Vec3::new(size.x, 0.1, size.y),
            garment_volume(kind),
        ) else {
            return Some(());
        };
        for _ in 0..40 {
            let lies = weighted(self.rng, &mess.lies).clone();
            let yaw = self.rng.random_range(0.0..TAU);
            let Some((at, on, how)) = self.garment_spot(&lies, size) else {
                continue;
            };
            let rect = Rect::new(at.xz(), yaw, size / 2.0);
            let floor = matches!(on, Support::Floor | Support::Rug(_));
            if floor && !self.floor_ok(&rect, 0.15) {
                continue;
            }
            let free = |i: usize| !crate::show::anchored(&self.room, i);
            let on_free = (0..self.room.furniture.len()).any(|i| {
                free(i)
                    && !matches!(on, Support::Furniture(f, _) if f == i)
                    && !self.room.furniture[i].is_mat()
                    && self.room.furniture[i].rect.meets(&rect, CLOTH_SPREAD_M)
            });
            // Nor over the edge of a rug, where it never comes to rest.
            let spread = rect.grown(CLOTH_SPREAD_M);
            let over_edge = floor
                && self.room.furniture.iter().any(|f| {
                    f.is_mat()
                        && f.rect.meets(&spread, 0.0)
                        && !spread.corners().iter().all(|&c| f.rect.contains(c))
                });
            if on_free || over_edge {
                continue;
            }
            if let Support::Furniture(f, s) = on
                && s != usize::MAX
                && !surface_holds(&self.room.furniture[f], s, &rect, 0.0)
            {
                continue;
            }
            let same =
                |o: &Support| *o == on || (floor && matches!(o, Support::Floor | Support::Rug(_)));
            let clash = self
                .room
                .things
                .iter()
                .any(|t| same(&t.on) && t.rect.meets(&rect, CLOTH_SPREAD_M))
                || self
                    .room
                    .garments
                    .iter()
                    .any(|g| same(&g.on) && g.rect.meets(&rect, 0.01));
            if clash || !self.reachable(&rect) {
                continue;
            }
            self.room.garments.push(Garment {
                item: mess.item.clone(),
                kind,
                at,
                yaw,
                on,
                how,
                rect,
                mass_kg: mass,
                belongs: home,
                mess: true,
            });
            return Some(());
        }
        // Nowhere for it: one fewer.
        Some(())
    }

    fn garment_spot(&mut self, lies: &Lies, size: Vec2) -> Option<(Vec3, Support, Draped)> {
        match lies {
            Lies::ChairBack => {
                let chairs: Vec<usize> = (0..self.room.furniture.len())
                    .filter(|&f| self.room.furniture[f].class == "chair")
                    .collect();
                let c = *chairs.choose(self.rng)?;
                if self
                    .room
                    .garments
                    .iter()
                    .any(|g| g.on == Support::Furniture(c, usize::MAX))
                {
                    return None;
                }
                let f = &self.room.furniture[c];
                let back = f.rect.world(Vec2::new(0.0, -f.rect.half.y + 0.05));
                Some((
                    Vec3::new(back.x, f.height_m, back.y),
                    Support::Furniture(c, usize::MAX),
                    Draped::OverChairBack,
                ))
            }
            Lies::On(name) => {
                let f = *self.named(name).choose(self.rng)?;
                let piece = self.room.furniture[f].clone();
                let surfaces: Vec<usize> = (0..piece.surfaces.len())
                    .filter(|&s| piece.surfaces[s].behind.is_none())
                    .collect();
                if let Some(&s) = surfaces.choose(self.rng) {
                    let (middle, half, _) = piece.surface(s);
                    let room = (half - size / 2.0 - 0.03).max(Vec2::ZERO);
                    let mut local = Vec2::new(
                        self.rng.random_range(-1.0..=1.0),
                        self.rng.random_range(-1.0..=1.0),
                    ) * room;
                    // Mostly near a side, where the robot reaches it on a wide bed.
                    if self.rng.random_bool(0.7) {
                        let edge = (room.x - self.rng.random_range(0.0..0.25)).max(0.0);
                        local.x = edge.copysign(local.x);
                    }
                    let at = middle.xz() + turn(piece.rect.yaw, local);
                    Some((
                        Vec3::new(at.x, middle.y, at.y),
                        Support::Furniture(f, s),
                        Draped::Crumpled,
                    ))
                } else if let Look::Object(o) = piece.look {
                    let seat = seat_height(&self.objects.all[o], &piece.rect)?;
                    let local = Vec2::new(
                        self.rng.random_range(-0.3..0.3) * piece.rect.half.x,
                        0.1 * piece.rect.half.y,
                    );
                    let at = piece.rect.world(local);
                    Some((
                        Vec3::new(at.x, piece.base_m + seat, at.y),
                        Support::Furniture(f, usize::MAX),
                        Draped::Crumpled,
                    ))
                } else {
                    None
                }
            }
            _ => {
                let at = match lies {
                    Lies::Near(name, d) => {
                        let f = *self.named(name).choose(self.rng)?;
                        let r = self.room.furniture[f].rect.grown(*d);
                        r.world(
                            Vec2::new(
                                self.rng.random_range(-1.0..1.0),
                                self.rng.random_range(-1.0..1.0),
                            ) * r.half,
                        )
                    }
                    _ => {
                        let s = self.room.floor.size / 2.0;
                        Vec2::new(
                            self.rng.random_range(-s.x..s.x),
                            self.rng.random_range(-s.y..s.y),
                        )
                    }
                };
                let rug = self
                    .room
                    .furniture
                    .iter()
                    .position(|f| f.is_mat() && f.rect.contains(at));
                let (y, on) = match rug.map(|r| (r, &self.room.furniture[r].look)) {
                    Some((r, Look::Mat { thickness_m, .. })) => (*thickness_m, Support::Rug(r)),
                    _ => (0.0, Support::Floor),
                };
                Some((Vec3::new(at.x, y, at.y), on, Draped::Crumpled))
            }
        }
    }

    /// Dirt in squares of `DIRT_CELL_M` that the engine scatters specks in, each square wholly
    /// where dirt can lie.
    fn dirt(&mut self) {
        let mut scatters: Vec<Scatter> = Vec::new();
        for zone in self.recipe.dirt.clone() {
            let grams = triangle(self.rng, zone.grams);
            let shares: f32 = zone.kinds.iter().map(|k| k.0).sum();
            for (area, on, height) in self.areas(&zone.area) {
                let squares = self.dirt_squares(&area, on);
                let area_m2 = squares.len() as f32 * DIRT_CELL_M * DIRT_CELL_M;
                // Dirt the robot can't get to, such as behind a row of furniture, isn't
                // its job (rule P6).
                let r = self.config.robot_radius_m;
                let out_of_reach = matches!(on, Support::Floor | Support::Rug(_))
                    && !self
                        .reached
                        .as_ref()
                        .is_some_and(|reached| reached.near(r + 0.1, |p| area.distance(p)));
                if area_m2 < 0.01 || out_of_reach {
                    continue;
                }
                let index = self.room.dirt_zones.len();
                self.room.dirt_zones.push(DirtZone {
                    name: area_name(&zone.area),
                    area,
                    on,
                    height_m: height,
                    grams_per_m2: grams,
                    allowed: (zone.grams.0, zone.grams.2),
                    area_m2,
                });
                let square_kg = grams / 1000.0 * DIRT_CELL_M * DIRT_CELL_M;
                for low in squares {
                    for (share, kind) in &zone.kinds {
                        // A little more or less in each square.
                        let kg = square_kg * share / shares * self.rng.random_range(0.5..1.5);
                        scatters.push(Scatter {
                            kind: *kind,
                            count: 0,
                            low,
                            high: low + DIRT_CELL_M,
                            height_m: height,
                            on,
                            kg,
                            zone: index,
                        });
                    }
                }
            }
        }
        // Each kind gets its share of the specks by mass, or as many as it really has if fewer:
        // a gram of sand is 27 000 grains, a gram of fluff 200 balls.
        let total: f64 = scatters.iter().map(|s| f64::from(s.kg)).sum();
        let budget = f64::from(self.config.dirt_specks);
        let mut scale = [1.0f64; Dirt::ALL.len()];
        for (k, kind) in Dirt::ALL.iter().enumerate() {
            let kg: f64 = scatters
                .iter()
                .filter(|s| s.kind == *kind)
                .map(|s| f64::from(s.kg))
                .sum();
            let real = kg / f64::from(kind.speck_kg());
            if real > 0.0 {
                scale[k] = (budget * kg / total.max(1e-12) / real).min(1.0);
            }
        }
        // Rounded so that the fractions carry over, and the total stays right.
        let mut carry = [0.0f64; Dirt::ALL.len()];
        for s in &mut scatters {
            let k = Dirt::ALL.iter().position(|d| *d == s.kind).expect("a kind");
            let want = f64::from(s.kg / s.kind.speck_kg()) * scale[k] + carry[k];
            s.count = want.floor() as u32;
            carry[k] = want - f64::from(s.count);
        }
        scatters.retain(|s| s.count > 0);
        self.room.dirt = scatters;
    }

    /// Lower corners of the squares of an area where dirt can lie.
    fn dirt_squares(&self, area: &Rect, on: Support) -> Vec<Vec2> {
        let corners = area.corners();
        let low = corners.iter().fold(Vec2::INFINITY, |a, &c| a.min(c));
        let high = corners.iter().fold(Vec2::NEG_INFINITY, |a, &c| a.max(c));
        let n = ((high - low) / DIRT_CELL_M).floor().as_uvec2();
        let mut squares = Vec::new();
        for i in 0..n.x {
            for j in 0..n.y {
                let a = low + Vec2::new(i as f32, j as f32) * DIRT_CELL_M;
                let (e, f) = (0.005, DIRT_CELL_M - 0.005);
                let points = [
                    a + e,
                    a + Vec2::new(f, e),
                    a + Vec2::new(e, f),
                    a + f,
                    a + DIRT_CELL_M / 2.0,
                ];
                if points
                    .iter()
                    .all(|&p| area.contains(p) && self.dirt_ok(p, on))
                {
                    squares.push(a);
                }
            }
        }
        squares
    }

    /// Whether dirt can lie there: on its surface, and on the floor not under furniture that
    /// stands on it all over.
    fn dirt_ok(&self, at: Vec2, on: Support) -> bool {
        match on {
            Support::Furniture(f, s) => {
                let piece = &self.room.furniture[f];
                let surface = &piece.surfaces[s];
                (piece.rect.local(at) - surface.at.xz())
                    .abs()
                    .cmple(surface.half)
                    .all()
            }
            Support::Rug(r) => self.room.furniture[r].rect.contains(at),
            Support::Floor => {
                self.room.floor.holds(at, 0.0)
                    && self.room.furniture.iter().all(|f| {
                        if f.is_mat() {
                            !f.rect.contains(at)
                        } else {
                            f.base_m > 0.3 || f.under_m >= 0.03 || f.rect.distance(at) > 0.003
                        }
                    })
                    && self
                        .room
                        .radiators
                        .iter()
                        .all(|(r, _, _)| r.distance(at) > 0.003)
            }
        }
    }

    /// The rectangles of a dirt zone, what they lie on, and how high.
    fn areas(&self, area: &Area) -> Vec<(Rect, Support, f32)> {
        let walls = &self.room.walls;
        let floor = |r: Rect| (r, Support::Floor, 0.0);
        let strip = |d: &Door, width: f32, depth: f32| {
            let wall = &walls[d.wall];
            let at = d.middle(walls) + wall.inward() * depth / 2.0;
            floor(Rect::new(
                at,
                yaw_of(wall.inward()),
                Vec2::new(width / 2.0, depth / 2.0),
            ))
        };
        match area {
            Area::OpenFloor => vec![floor(Rect::new(
                Vec2::ZERO,
                0.0,
                self.room.floor.size / 2.0,
            ))],
            Area::Entry(depth) => {
                let fronts = self.room.doors.iter().filter(|d| d.front);
                fronts.map(|d| strip(d, d.width_m + 0.4, *depth)).collect()
            }
            Area::Doorways(depth) => {
                let inner = self.room.doors.iter().filter(|d| !d.front);
                inner.map(|d| strip(d, d.width_m, *depth)).collect()
            }
            Area::Around(name, by) => self
                .named(name)
                .into_iter()
                .map(|f| floor(self.room.furniture[f].rect.grown(*by)))
                .collect(),
            Area::Front(name, depth) => self
                .named(name)
                .into_iter()
                .map(|f| floor(self.room.furniture[f].rect.front(*depth)))
                .collect(),
            Area::Beside(name, width) => self
                .named(name)
                .into_iter()
                .flat_map(|f| {
                    let r = self.room.furniture[f].rect;
                    [-1.0, 1.0].map(|s| {
                        let at = r.world(Vec2::new(s * (r.half.x + width / 2.0), 0.0));
                        floor(Rect::new(at, r.yaw, Vec2::new(width / 2.0, r.half.y)))
                    })
                })
                .collect(),
            Area::Walls(depth) => walls
                .iter()
                .map(|w| {
                    let at = (w.from + w.to) / 2.0 + w.inward() * depth / 2.0;
                    floor(Rect::new(
                        at,
                        yaw_of(w.inward()),
                        Vec2::new(w.length() / 2.0, depth / 2.0),
                    ))
                })
                .collect(),
            Area::Rugs => (0..self.room.furniture.len())
                .filter_map(|f| match self.room.furniture[f].look {
                    Look::Mat { thickness_m, .. } => {
                        Some((self.room.furniture[f].rect, Support::Rug(f), thickness_m))
                    }
                    _ => None,
                })
                .collect(),
            Area::Tops => {
                let mut tops = Vec::new();
                for (f, piece) in self.room.furniture.iter().enumerate() {
                    for (s, surface) in piece.surfaces.iter().enumerate() {
                        let skip = surface.behind.is_some()
                            || matches!(surface.name.as_str(), "sink" | "bed" | "seat" | "inside");
                        let (middle, half, yaw) = piece.surface(s);
                        if !skip && middle.y >= 0.3 {
                            tops.push((
                                Rect::new(middle.xz(), yaw, half),
                                Support::Furniture(f, s),
                                middle.y,
                            ));
                        }
                    }
                }
                tops
            }
        }
    }
}

fn kitchen_piece(name: &str, class: &str, rect: Rect, height: f32, built: Built) -> Furniture {
    Furniture {
        name: name.into(),
        class: class.into(),
        rect,
        base_m: 0.0,
        height_m: height,
        under_m: 0.0,
        surfaces: built.surfaces.clone(),
        look: Look::Built(Box::new(built)),
        loose: false,
        wall_gap_m: Some(0.002),
        partner: None,
    }
}

fn area_name(area: &Area) -> String {
    match area {
        Area::OpenFloor => "open floor".into(),
        Area::Entry(_) => "entry".into(),
        Area::Doorways(_) => "doorway".into(),
        Area::Around(name, _) => format!("around the {name}"),
        Area::Front(name, _) => format!("in front of the {name}"),
        Area::Beside(name, _) => format!("beside the {name}"),
        Area::Walls(_) => "along the walls".into(),
        Area::Rugs => "rug".into(),
        Area::Tops => "tops".into(),
    }
}

fn home_surface(name: &str, surface: &Surface) -> bool {
    let s = surface.name.as_str();
    match name {
        "sink" => s == "sink",
        "counter" => s == "top",
        "bed head" => s == "bed",
        "drawer" => s == "drawer",
        "wardrobe" | "cupboard" | "fridge" | "dishwasher" => surface.behind.is_some(),
        "toy box" | "laundry basket" | "toy bin" | "umbrella stand" => s == "inside" || s == "cube",
        "shoe rack" | "bookshelf" => matches!(s, "shelf" | "cube" | "shoe shelf"),
        _ => matches!(s, "top" | "seat"),
    }
}

/// Plates stack and bowls nest: each takes some 40 % of its box in a pile.
pub fn stowed_volume(objects: &Objects, object: usize) -> f32 {
    let o = &objects.all[object];
    let nests = matches!(o.spec.class.as_str(), "plate" | "bowl");
    o.size().element_product() * if nests { 0.4 } else { 1.0 }
}

/// Volume of what belongs in a home.
pub fn used_volume(room: &Interior, objects: &Objects, home: usize) -> f32 {
    let things = room.things.iter().filter(|t| t.belongs == home);
    let garments = room.garments.iter().filter(|g| g.belongs == home);
    things
        .map(|t| stowed_volume(objects, t.object))
        .sum::<f32>()
        + garments.map(|g| garment_volume(g.kind)).sum::<f32>()
}

/// Things in a room of this mess level, from the counts of a messy one.
fn mess_count(rng: &mut ChaCha8Rng, level: u8, (low, high): (u8, u8)) -> usize {
    let messy = rng.random_range(low..=high.max(low)) as f32;
    let n = match level {
        0 => 0.0,
        1 => (messy * rng.random_range(0.3..0.5)).ceil(),
        2 => messy,
        _ => (messy * 1.5).round(),
    };
    n as usize
}

/// The count that rule M7 allows for an item at a mess level.
pub fn mess_range(level: u8, (low, high): (u8, u8)) -> (usize, usize) {
    let (low, high) = (f32::from(low), f32::from(high));
    let (a, b) = match level {
        0 => (0.0, 0.0),
        1 => ((low * 0.3).ceil(), (high * 0.5).ceil()),
        2 => (low, high),
        _ => ((low * 1.5).round(), (high * 1.5).round()),
    };
    (a as usize, b as usize)
}

/// Footprint of a heap of cloth, and its mass.
/// A crumpled garment spreads past its footprint; cloth that lies on a thing never comes to rest.
const CLOTH_SPREAD_M: f32 = 0.12;

pub fn garment_size(kind: GarmentKind) -> (Vec2, f32) {
    // Masses are the engine's cloth: its cut times its fabric's weight (see `show::cloth_of`).
    match kind {
        GarmentKind::Shirt => (Vec2::new(0.30, 0.25), 0.15),
        GarmentKind::Trousers => (Vec2::new(0.40, 0.30), 0.45),
        GarmentKind::Sock => (Vec2::new(0.10, 0.22), 0.02),
        GarmentKind::Jacket => (Vec2::new(0.45, 0.35), 0.70),
        GarmentKind::Scarf => (Vec2::new(0.30, 0.20), 0.15),
        GarmentKind::Towel => (Vec2::new(0.45, 0.40), 0.49),
        GarmentKind::DishTowel => (Vec2::new(0.25, 0.20), 0.07),
        GarmentKind::Blanket => (Vec2::new(0.55, 0.45), 0.80),
    }
}

pub fn garment_volume(kind: GarmentKind) -> f32 {
    let (size, _) = garment_size(kind);
    size.x * size.y * 0.08
}

/// How a thing lying so is tilted, and the box around it when also turned by `yaw`.
pub fn turned_bounds(
    objects: &Objects,
    object: usize,
    lying: Lying,
    yaw: f32,
) -> (Quat, Vec3, Vec3) {
    let (low, high) = objects.all[object].mesh.bounds();
    let tilt = tilt(objects, object, lying);
    let (lo, hi) = turned_box(low, high, Quat::from_rotation_y(yaw) * tilt);
    (tilt, lo, hi)
}

fn tilt(objects: &Objects, object: usize, lying: Lying) -> Quat {
    let size = objects.all[object].size();
    match lying {
        Lying::Upright => Quat::IDENTITY,
        // On its side, about its longer flat axis.
        Lying::Tipped | Lying::Flat if size.x >= size.z => Quat::from_rotation_x(FRAC_PI_2),
        Lying::Tipped | Lying::Flat => Quat::from_rotation_z(FRAC_PI_2),
    }
}

/// So, or the other way if it would fall over so and not that way.
fn steady(objects: &Objects, object: usize, lying: Lying) -> Lying {
    let other = if lying == Lying::Upright {
        Lying::Tipped
    } else {
        Lying::Upright
    };
    let stands = |l| objects.all[object].balance.stands(tilt(objects, object, l));
    match (stands(lying), stands(other)) {
        (false, true) => other,
        // Standing neither way, it lies down, where it soon comes to rest.
        (false, false) => Lying::Tipped,
        _ => lying,
    }
}

fn turned_box(low: Vec3, high: Vec3, rotation: Quat) -> (Vec3, Vec3) {
    let mut lo = Vec3::INFINITY;
    let mut hi = Vec3::NEG_INFINITY;
    for i in 0..8 {
        let pick = |bit: u32, a: f32, b: f32| if i & bit == 0 { a } else { b };
        let corner = Vec3::new(
            pick(1, low.x, high.x),
            pick(2, low.y, high.y),
            pick(4, low.z, high.z),
        );
        let p = rotation * corner;
        lo = lo.min(p);
        hi = hi.max(p);
    }
    (lo, hi)
}

/// The footprint of a thing at a pose.
pub fn footprint(objects: &Objects, object: usize, pose: &Transform) -> Rect {
    let (low, high) = objects.all[object].mesh.bounds();
    // In the frame turned by the thing's heading only, so that the rectangle hugs it.
    let up = pose.rotation * Vec3::Y;
    let flat = if up.y.abs() > 0.7 {
        pose.rotation * Vec3::Z
    } else {
        pose.rotation * Vec3::X
    };
    let yaw = flat.x.atan2(flat.z);
    let (lo, hi) = turned_box(low, high, Quat::from_rotation_y(-yaw) * pose.rotation);
    let middle = turn(yaw, ((lo + hi) / 2.0).xz());
    Rect::new(pose.translation.xz() + middle, yaw, (hi - lo).xz() / 2.0)
}

/// Whether a footprint's middle lies on a surface, at least `margin` inside its edge.
pub fn surface_holds(piece: &Furniture, s: usize, rect: &Rect, margin: f32) -> bool {
    let Some(surface) = piece.surfaces.get(s) else {
        return true;
    };
    let local = piece.rect.local(rect.at) - surface.at.xz();
    (surface.half - local.abs()).min_element() >= margin - 1e-4
}

/// Height of the seat or top of a downloaded piece: a low third of the heights near its middle.
pub fn seat_height(object: &crate::load::Object, rect: &Rect) -> Option<f32> {
    let mut heights: Vec<f32> = Vec::new();
    for i in 0..5 {
        for j in 0..5 {
            let local = Vec2::new(
                (i as f32 / 4.0 - 0.5) * 1.2 * rect.half.x,
                (j as f32 / 4.0 - 0.3) * rect.half.y,
            );
            heights.extend(object.top.height(local));
        }
    }
    heights.sort_by(f32::total_cmp);
    heights.get(heights.len() / 3).copied()
}

/// The layout around an interior: pieces for the old API, the start and the light.
fn layout(
    rng: &mut ChaCha8Rng,
    interior: Interior,
    config: &FurnishConfig,
    objects: &Objects,
) -> Option<RoomLayout> {
    let mut pieces = Vec::new();
    for f in &interior.furniture {
        if let Look::Object(o) = f.look
            && f.base_m == 0.0
        {
            pieces.push(Piece::placed(o, f.rect.at, f.rect.yaw, f.rect.half));
        }
    }
    for t in &interior.things {
        if matches!(t.on, Support::Floor | Support::Rug(_)) {
            pieces.push(Piece::placed(t.object, t.rect.at, t.rect.yaw, t.rect.half));
        }
    }
    if pieces.is_empty() {
        return None;
    }
    let target = match &config.target {
        Some(class) => pieces
            .iter()
            .position(|p| &objects.all[p.object].spec.class == class)?,
        None => 0,
    };
    let radius = config.robot_radius_m;
    let door = &interior.doors[0];
    let steps = door_steps(&interior, door, radius);
    let reached = Reached::new(&interior, &steps, |p| interior.is_free(p, radius));
    let middle = door.middle(&interior.walls);
    let sweep = door.sweep(&interior.walls);
    let kept = |p: &Vec2| {
        interior
            .wall_space
            .is_some_and(|w| w.distance(*p) <= radius)
    };
    let points: Vec<Vec2> = reached
        .points
        .iter()
        .copied()
        .filter(|p| !kept(p))
        .collect();
    let near: Vec<Vec2> = points
        .iter()
        .copied()
        .filter(|p| {
            (0.7..1.6).contains(&p.distance(middle)) && sweep.is_none_or(|s| !s.contains(*p))
        })
        .collect();
    let mut start = *near.choose(rng).or(points.choose(rng))?;
    // Drawn again only where it would stand in a door, so that other rooms stay as they were.
    if !interior.clear_of_leaves(start, radius) {
        let clear = |p: &&Vec2| interior.clear_of_leaves(**p, radius);
        let near: Vec<&Vec2> = near.iter().filter(clear).collect();
        let points: Vec<&Vec2> = points.iter().filter(clear).collect();
        start = **near.choose(rng).or(points.choose(rng))?;
    }
    let side = interior.floor.size.max_element();
    let mut light = config.lighting.clone();
    light.room_height_m = interior.ceiling_m;
    light.kinds.retain(|k| *k != LightingKind::Outdoors);
    if interior.windows.is_empty() {
        light.kinds.retain(|k| *k != LightingKind::SunThroughWindow);
    }
    if light.kinds.is_empty() {
        light.kinds = vec![LightingKind::Home];
    }
    let mut lighting = Lighting::generate(rng.random(), side, 0, &light);
    crate::show::fit_light(&mut lighting, &interior);
    // Facing the middle of the room.
    let to = (-start).normalize_or(Vec2::Y);
    let heading = (-to.x).atan2(-to.y);
    let floor = rng.random_range(0..objects.floors.len().max(1));
    Some(RoomLayout::from_interior(
        side, pieces, start, heading, target, lighting, floor, interior,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::load::Place;
    use crate::recipe::ROOM_TYPES;

    /// The real objects if they are there, else boxes of about their size.
    fn objects() -> Objects {
        if let Ok(objects) = Objects::load(&crate::default_folder()) {
            return objects;
        }
        let furniture = |id: &str| match id {
            id if id.starts_with("sofa") => Some(Vec3::new(2.0, 0.85, 0.9)),
            "armchair" | "green_chair" | "lounge_chair" => Some(Vec3::new(0.8, 0.9, 0.85)),
            "dining_chair" | "plastic_chair" | "school_chair" => Some(Vec3::new(0.45, 0.9, 0.5)),
            id if id.starts_with("basket") || id == "bin_small" => Some(Vec3::splat(0.4)),
            "waste_basket" => Some(Vec3::new(0.3, 0.35, 0.3)),
            "desk_lamp" => Some(Vec3::new(0.2, 0.45, 0.2)),
            "mirror" => Some(Vec3::new(0.5, 1.4, 0.04)),
            "plant" | "plant_tall" => Some(Vec3::new(0.45, 1.1, 0.45)),
            "side_table" | "side_table_tall" => Some(Vec3::new(0.5, 0.55, 0.5)),
            _ => None,
        };
        let mut all = crate::made::things();
        let mut add = |id: &str, class: &str| {
            if all.iter().any(|o| o.spec.id == id) {
                return;
            }
            let size = furniture(id).unwrap_or(Vec3::new(0.12, 0.08, 0.12));
            let mut object = crate::made::one_box(id, class, 0.3, size, Color::WHITE);
            if furniture(id).is_some() {
                object.spec.place = Place::Furniture;
            }
            all.push(object);
        };
        for name in ROOM_TYPES {
            let recipe = Recipe::named(name).unwrap();
            for item in &recipe.furniture {
                for (_, look) in &item.looks {
                    if let Make::Object(ids) = look {
                        let class = item.class.as_deref().unwrap_or(&item.name);
                        ids.iter().for_each(|id| add(id, class));
                    }
                }
            }
            for mess in &recipe.mess {
                mess.things.iter().for_each(|id| add(id, &mess.item));
            }
            for decor in &recipe.decor {
                decor.things.iter().for_each(|id| add(id, id));
            }
        }
        Objects::new(all, Vec::new())
    }

    fn summary(room: &RoomLayout) -> String {
        format!("{:?} {:?} {:?}", room.pieces, room.start, room.interior)
    }

    #[test]
    fn same_seed_same_room() {
        let objects = objects();
        let config = FurnishConfig {
            mess: Some(2),
            ..Default::default()
        };
        for name in ROOM_TYPES {
            let recipe = Recipe::named(name).unwrap();
            let make = |seed| RoomLayout::furnish(seed, &recipe, &config, &objects).unwrap();
            assert_eq!(summary(&make(7)), summary(&make(7)));
            assert_ne!(summary(&make(7)), summary(&make(8)));
        }
    }

    #[test]
    fn varied_rooms_keep_the_rules_and_off_is_as_before() {
        let objects = objects();
        let off = FurnishConfig {
            mess: Some(2),
            ..Default::default()
        };
        let on = FurnishConfig {
            variation: Some(Variation::default()),
            ..off.clone()
        };
        for name in ROOM_TYPES {
            let recipe = Recipe::named(name).unwrap();
            let plain = RoomLayout::furnish(4, &recipe, &off, &objects).unwrap();
            assert!(std::ptr::eq(plain.objects(&objects), &objects));
            for seed in 0..5 {
                let room = RoomLayout::furnish(seed, &recipe, &on, &objects).unwrap();
                let varied = room.objects(&objects);
                assert!(!std::ptr::eq(varied, &objects));
                let must: Vec<_> = rules::check(&room, &objects)
                    .into_iter()
                    .filter(|v| v.must)
                    .collect();
                assert!(must.is_empty(), "{name} {seed}: {must:?}");
            }
        }
    }

    #[test]
    fn every_kind_of_room_runs_in_physics() {
        let objects = objects();
        for name in ROOM_TYPES {
            let recipe = Recipe::named(name).unwrap();
            let config = FurnishConfig {
                mess: Some(3),
                dirt_specks: 2000,
                garments: 2,
                ..Default::default()
            };
            let room = RoomLayout::furnish(1, &recipe, &config, &objects).unwrap();
            let mut app = engine::prelude::headless_app(0);
            app.add_plugins(engine::prelude::DirtPlugin);
            let floor = engine::prelude::MaterialSpec::default();
            let world = app.world_mut();
            let mut queue = bevy::ecs::world::CommandQueue::default();
            room.spawn(&mut Commands::new(&mut queue, world), &objects, &floor);
            queue.apply(world);
            app.finish();
            app.cleanup();
            for _ in 0..30 {
                app.update();
            }
            let specks = app.world().resource::<engine::prelude::Dirt>().count();
            assert!(specks > 1000, "{name}: {specks} specks");
            let world = app.world_mut();
            let cloths: Vec<f32> = world
                .query::<&engine::prelude::ClothShape>()
                .iter(world)
                .map(|c| c.mass_kg.iter().sum())
                .collect();
            let garments = &room.interior.as_ref().unwrap().garments;
            assert_eq!(cloths.len(), garments.len(), "{name}");
            let (cloth, said): (f32, f32) = (
                cloths.iter().sum(),
                garments.iter().map(|g| g.mass_kg).sum(),
            );
            assert!(
                (cloth - said).abs() <= 0.15 * said + 0.01,
                "{name}: {cloth} kg of cloth, {said} kg said"
            );
        }
    }

    #[test]
    fn wall_space_is_kept_free() {
        let objects = objects();
        let config = FurnishConfig {
            mess: Some(3),
            robot_radius_m: 0.3,
            wall_space: Some(Vec2::new(1.4, 1.0)),
            ..Default::default()
        };
        for name in ROOM_TYPES {
            let recipe = Recipe::named(name).unwrap();
            for seed in 0..20 {
                let room = RoomLayout::furnish(seed, &recipe, &config, &objects)
                    .unwrap_or_else(|e| panic!("{name} {seed}: {e}"));
                let interior = room.interior.as_ref().unwrap();
                let kept = interior.wall_space.unwrap();
                assert!(
                    kept.distance(room.start) > 0.3,
                    "{name} {seed}: starts in it"
                );
                for f in &interior.furniture {
                    let over = f.is_mat() || f.base_m >= 1.0;
                    assert!(
                        over || !f.rect.meets(&kept, 0.0),
                        "{name} {seed}: {}",
                        f.name
                    );
                }
                for t in &interior.things {
                    let on_floor = matches!(t.on, Support::Floor | Support::Rug(_));
                    assert!(
                        !on_floor || !t.rect.meets(&kept, 0.0),
                        "{name} {seed}: {}",
                        t.item
                    );
                }
            }
        }
    }

    #[test]
    fn nothing_starts_inside_anything_else() {
        let objects = objects();
        for variation in [None, Some(Variation::default())] {
            let config = FurnishConfig {
                mess: Some(3),
                variation,
                ..Default::default()
            };
            nothing_inside(&config, &objects);
        }
    }

    fn nothing_inside(config: &FurnishConfig, objects: &Objects) {
        for name in ROOM_TYPES {
            let recipe = Recipe::named(name).unwrap();
            for seed in 0..10 {
                let room = RoomLayout::furnish(seed, &recipe, config, objects).unwrap();
                let mut app = engine::prelude::headless_app(0);
                let floor = engine::prelude::MaterialSpec::default();
                let world = app.world_mut();
                let mut queue = bevy::ecs::world::CommandQueue::default();
                room.spawn(&mut Commands::new(&mut queue, world), objects, &floor);
                queue.apply(world);
                app.finish();
                app.cleanup();
                app.update();
                let mut physics = app.world_mut().resource_mut::<engine::prelude::Physics>();
                let overlaps = physics.overlaps(0.002);
                assert!(
                    overlaps.is_empty(),
                    "{name} {seed} {:?}: {overlaps:?}",
                    config.variation
                );
            }
        }
    }

    #[test]
    fn every_room_keeps_every_must_rule() {
        let objects = objects();
        let config = FurnishConfig::default();
        for name in ROOM_TYPES {
            let recipe = Recipe::named(name).unwrap();
            for seed in 0..200 {
                let room = RoomLayout::furnish(seed, &recipe, &config, &objects)
                    .unwrap_or_else(|e| panic!("{name} {seed}: {e}"));
                let broken: Vec<_> = rules::check(&room, &objects)
                    .into_iter()
                    .filter(|v| v.must)
                    .collect();
                assert!(broken.is_empty(), "{name} {seed}: {broken:?}");
                let interior = room.interior.as_ref().unwrap();
                for f in &interior.furniture {
                    let Some(built) = f.built() else { continue };
                    let moving = built.moving.iter().flat_map(|m| &m.panels);
                    for panel in built.panels.iter().chain(moving) {
                        let size = panel.size;
                        assert!(size.min_element() > 0.0, "{name} {seed}: {} {size}", f.name);
                    }
                }
            }
        }
    }
}
