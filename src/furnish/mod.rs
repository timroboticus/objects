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

mod beside;
mod dirt;
mod draw;
mod fit;
mod furniture;
mod homes;
mod kitchen;
mod mess;
mod pose;
mod reach;
mod shell;
mod solids;
#[cfg(test)]
mod tests;

pub use homes::used_volume;
pub use mess::{garment_size, mess_range};
pub use pose::surface_holds;
pub use reach::{Reached, door_steps};

use draw::*;
use homes::*;
use mess::*;
use pose::*;
use reach::*;
use solids::*;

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
            pieces.push(Piece::placed(o, f.rect));
        }
    }
    for t in &interior.things {
        if matches!(t.on, Support::Floor | Support::Rug(_)) {
            pieces.push(Piece::placed(t.object, t.rect));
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
