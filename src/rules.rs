//! The rules that a room made from a recipe must pass: section 9 of `docs/rooms/rooms.md` in the
//! project root.

use std::collections::HashMap;

use bevy::prelude::*;

use crate::built::Motion;
use crate::furnish::{Reached, door_steps, garment_size, mess_range, used_volume};
use crate::interior::Rect;
use crate::interior::*;
use crate::load::Objects;
use crate::recipe::Recipe;
use crate::room::RoomLayout;

/// A rule that a room breaks.
#[derive(Clone, Debug, PartialEq)]
pub struct Violation {
    /// Such as `D2`.
    pub rule: &'static str,
    /// The room is no good; otherwise it should not, and a room may break two such rules.
    pub must: bool,
    pub what: String,
}

/// Every rule, and whether it must hold.
pub const RULES: [(&str, bool); 45] = [
    ("G1", true),
    ("G2", true),
    ("G3", true),
    ("G4", true),
    ("G5", true),
    ("G6", false),
    ("D1", true),
    ("D2", true),
    ("D3", false),
    ("D4", true),
    ("D5", false),
    ("D6", true),
    ("D7", true),
    ("D8", true),
    ("P1", true),
    ("P2", true),
    ("P3", false),
    ("P4", true),
    ("P5", false),
    ("P6", true),
    ("F1", true),
    ("F2", true),
    ("F3", true),
    ("F4", false),
    ("F5", false),
    ("F6", true),
    ("F7", false),
    ("F8", true),
    ("F9", true),
    ("F10", true),
    ("F11", true),
    ("M1", true),
    ("M2", false),
    ("M3", true),
    ("M4", true),
    ("M5", true),
    ("M6", true),
    ("M7", true),
    ("M8", false),
    ("M9", false),
    ("R1", true),
    ("R2", true),
    ("R3", true),
    ("C5", true),
    ("C6", true),
];

/// The rules that a room breaks, at most one violation per rule. Rooms from
/// [`RoomLayout::generate`] have no interior and break none.
/// How often rooms made from a recipe hold a piece or a mess item, against what the recipe
/// asks. It should be at least 0.7 of it ([`Presence::ok`]).
#[derive(Clone, Debug)]
pub struct Presence {
    pub name: String,
    /// A mess item, counted per room; otherwise a piece, as a share of rooms.
    pub mess: bool,
    pub wanted: f32,
    pub placed: f32,
}

impl Presence {
    pub fn ok(&self) -> bool {
        self.placed >= 0.7 * self.wanted - 1e-4
    }
}

/// Presence of every piece and mess item of a recipe in rooms made from it. A piece that needs
/// another (`with`) is counted only in rooms that have that one.
pub fn presence(recipe: &Recipe, rooms: &[&Interior]) -> Vec<Presence> {
    let has = |room: &Interior, name: &str| room.furniture.iter().any(|f| f.name == name);
    let mut found: Vec<Presence> = Vec::new();
    for item in &recipe.furniture {
        if let Some(seen) = found.iter_mut().find(|p| p.name == item.name) {
            // Another look of the same piece, when the first isn't there.
            seen.wanted += (1.0 - seen.wanted) * item.p;
            continue;
        }
        let counted: Vec<&&Interior> = rooms
            .iter()
            .filter(|r| item.with.iter().all(|w| has(r, w)))
            .collect();
        let placed = counted.iter().filter(|r| has(r, &item.name)).count();
        found.push(Presence {
            name: item.name.clone(),
            mess: false,
            wanted: item.p.min(1.0),
            placed: placed as f32 / counted.len().max(1) as f32,
        });
    }
    for item in &recipe.mess {
        let mut wanted = 0.0;
        let mut placed = 0;
        for room in rooms {
            let (low, high) = mess_range(room.mess, item.count);
            wanted += item.p * (low + high) as f32 / 2.0;
            placed += room
                .things
                .iter()
                .filter(|t| t.mess && t.item == item.item)
                .count()
                + room.garments.iter().filter(|g| g.item == item.item).count();
        }
        let n = rooms.len().max(1) as f32;
        found.push(Presence {
            name: item.item.clone(),
            mess: true,
            wanted: wanted / n,
            placed: placed as f32 / n,
        });
    }
    found
}

pub fn check(layout: &RoomLayout, objects: &Objects) -> Vec<Violation> {
    let Some(room) = &layout.interior else {
        return Vec::new();
    };
    let objects = layout.objects(objects);
    let mut found: HashMap<&'static str, Vec<String>> = HashMap::new();
    let mut add = |rule: &'static str, what: String| found.entry(rule).or_default().push(what);
    Checks::new(room, objects).run(&mut add);
    let mut out: Vec<Violation> = RULES
        .iter()
        .filter_map(|&(rule, must)| {
            let what = found.remove(rule)?;
            let more = if what.len() > 1 {
                format!(" (and {} more)", what.len() - 1)
            } else {
                String::new()
            };
            Some(Violation {
                rule,
                must,
                what: format!("{}{more}", what[0]),
            })
        })
        .collect();
    out.sort_by_key(|v| !v.must);
    out
}

struct Checks<'a> {
    room: &'a Interior,
    objects: &'a Objects,
    r: f32,
    /// Where the robot can stand, from the first door.
    robot: Reached,
}

/// Pieces that stand on the floor and block the robot.
fn standing(f: &Furniture) -> bool {
    !f.is_mat() && f.base_m < 0.5
}

fn on_floor(on: Support) -> bool {
    matches!(on, Support::Floor | Support::Rug(_))
}

impl<'a> Checks<'a> {
    fn new(room: &'a Interior, objects: &'a Objects) -> Self {
        let r = room.reach.radius_m;
        let steps = door_steps(room, &room.doors[0], r);
        let robot = Reached::new(room, &steps, |p| room.is_free(p, r));
        Self {
            room,
            objects,
            r,
            robot,
        }
    }

    fn walls(&self) -> &[Wall] {
        &self.room.walls
    }

    fn run(&self, add: &mut impl FnMut(&'static str, String)) {
        self.geometry(add);
        self.doors(add);
        self.paths(add);
        self.furniture(add);
        self.mess(add);
        self.robot_rules(add);
    }

    fn geometry(&self, add: &mut impl FnMut(&'static str, String)) {
        let room = self.room;
        let recipe = &room.recipe;
        let area = room.floor.area();
        let (short, long) = room.floor.sides();
        let within = |v: f32, (a, b): (f32, f32)| v >= a - 1e-3 && v <= b + 1e-3;
        if !within(area, (recipe.area_m2.0, recipe.area_m2.2))
            || !within(short, recipe.short_m)
            || !within(long, recipe.long_m)
        {
            add(
                "G1",
                format!("floor {area:.1} m², {short:.2} x {long:.2} m"),
            );
        }
        if !(2.40 - 1e-3..=3.20 + 1e-3).contains(&room.ceiling_m) {
            add("G2", format!("ceiling {:.2} m", room.ceiling_m));
        }
        let pieces = &room.furniture;
        for (i, f) in pieces.iter().enumerate() {
            if !f.is_mat()
                && !f
                    .rect
                    .samples(0.1)
                    .iter()
                    .chain(f.rect.corners().iter())
                    .all(|&p| room.floor.holds(p, -0.003))
            {
                add("G3", format!("{} sticks through a wall", f.name));
            }
            for (j, g) in pieces.iter().enumerate().take(i) {
                if f.is_mat()
                    || g.is_mat()
                    || seated(f, g)
                    || on_top(f, g)
                    || (f.base_m >= 1.0) != (g.base_m >= 1.0)
                {
                    continue;
                }
                if f.rect.meets(&g.rect, -0.003) {
                    add("G3", format!("{} {i} and {} {j} overlap", f.name, g.name));
                }
            }
            let top = f.base_m + f.height_m;
            let limit = if f.base_m >= 1.0 {
                room.ceiling_m
            } else {
                room.ceiling_m - 0.05
            };
            if top > limit + 1e-3 {
                add("G4", format!("{} is {top:.2} m high", f.name));
            }
            for o in &room.windows {
                if standing_or_hung(f)
                    && top > o.sill_m - 0.05 + 1e-3
                    && f.base_m < o.head_m
                    && o.front(self.walls()).meets(&f.rect, -0.003)
                {
                    add("G5", format!("{} in front of a window", f.name));
                }
            }
        }
        for (rect, _, top) in &room.radiators {
            let depth = rect.half.y * 2.0;
            if !(0.08 - 1e-3..=0.12 + 1e-3).contains(&depth) {
                add("G6", format!("radiator {depth:.2} m deep"));
            }
            let front = rect.front(0.05);
            if pieces
                .iter()
                .any(|f| standing(f) && f.under_m < top + 0.05 && f.rect.meets(&front, -0.003))
            {
                add("G6", "furniture against a radiator".into());
            }
        }
    }

    fn doors(&self, add: &mut impl FnMut(&'static str, String)) {
        let room = self.room;
        let walls = self.walls();
        if room.doors.is_empty() {
            add("D1", "no door".into());
            return;
        }
        if room.recipe.doors.hall && room.doors.iter().filter(|d| d.front).count() != 1 {
            add("D1", "a hall without one front door".into());
        }
        let floor_rects: Vec<Rect> = self.floor_rects();
        for (d, door) in room.doors.iter().enumerate() {
            if let Some(sweep) = door.sweep(walls) {
                let blocked = room.furniture.iter().any(|f| {
                    let thick =
                        matches!(f.look, Look::Mat { thickness_m, .. } if thickness_m > 0.010);
                    (standing(f) || thick) && sweep.meets(&f.rect)
                }) || floor_rects.iter().any(|r| sweep.meets(r));
                if blocked {
                    add("D2", format!("door {d} can't swing open"));
                }
                for (e, other) in room.doors.iter().enumerate().take(d) {
                    if other.sweep(walls).is_some_and(|o| o.meets_sweep(&sweep)) {
                        add("D6", format!("doors {e} and {d} swing into each other"));
                    }
                }
                for (f, piece) in room.furniture.iter().enumerate() {
                    if let Some(b) = piece.built() {
                        for m in &b.moving {
                            if m.footprint(m.limits.1, &piece.rect)
                                .is_some_and(|r| sweep.meets(&r))
                            {
                                add("D6", format!("{} {f} opens into door {d}", piece.name));
                            }
                        }
                    }
                }
            }
            if let Some(leaf) = &door.leaf {
                let wall = walls[door.wall];
                let hinge_along = door.along_m - leaf.latch_side * door.width_m / 2.0;
                let corner = hinge_along.min(wall.length() - hinge_along);
                if !(0.10 - 1e-3..=0.30 + 1e-3).contains(&corner) {
                    add("D3", format!("door {d} hinge {corner:.2} m from a corner"));
                }
            }
            let front = door.front(walls);
            if room
                .furniture
                .iter()
                .any(|f| standing(f) && f.rect.meets(&front, -0.003))
                || floor_rects.iter().any(|r| r.meets(&front, -0.003))
            {
                add("D4", format!("something in front of door {d}"));
            }
            let wall = walls[door.wall];
            let side = door.leaf.as_ref().map_or(1.0, |l| l.latch_side);
            let at = door.middle(walls)
                + wall.along() * side * (door.width_m / 2.0 + 0.15)
                + wall.inward() * 0.06;
            let strip = Rect::new(at, yaw_of(wall.inward()), Vec2::new(0.15, 0.05));
            if room
                .furniture
                .iter()
                .any(|f| standing(f) && f.rect.meets(&strip, -0.003))
            {
                add("D5", format!("no free wall beside door {d}'s latch"));
            }
            let clear = door.clear_m();
            if clear < 0.80 - 1e-3 || clear < 2.0 * self.r + 0.15 {
                add("D8", format!("door {d} has {clear:.2} m clear"));
            }
        }
        for (i, piece) in room.furniture.iter().enumerate() {
            let Some(b) = piece.built() else { continue };
            if piece.base_m >= 1.0 || piece.loose {
                continue;
            }
            for m in &b.moving {
                let Some(open) = m.footprint(m.limits.1, &piece.rect) else {
                    continue;
                };
                let inside = open.corners().iter().all(|&p| room.floor.holds(p, -0.003));
                let hits = room.furniture.iter().enumerate().any(|(j, f)| {
                    j != i
                        && standing(f)
                        && !f.loose
                        && f.under_m < piece.base_m + m.handle_at(0.0).y
                        && f.rect.meets(&open, -0.003)
                });
                if !inside || hits {
                    add(
                        "D7",
                        format!("{} {i}'s {} can't open fully", piece.name, m.name),
                    );
                }
            }
        }
    }

    /// Footprints of things and clothes on the floor.
    fn floor_rects(&self) -> Vec<Rect> {
        let things = self
            .room
            .things
            .iter()
            .filter(|t| on_floor(t.on))
            .map(|t| t.rect);
        let garments = self
            .room
            .garments
            .iter()
            .filter(|g| on_floor(g.on))
            .map(|g| g.rect);
        things.chain(garments).collect()
    }

    /// Pieces whose fronts the robot must get to, with the middle of their front edge.
    fn fronts(&self) -> Vec<(usize, Rect)> {
        let room = self.room;
        (0..room.furniture.len())
            .filter(|&i| {
                let f = &room.furniture[i];
                standing(f)
                    && !f.loose
                    && f.base_m == 0.0
                    && f.built().is_some_and(|b| !b.moving.is_empty())
            })
            .map(|i| (i, room.furniture[i].rect.front(0.02)))
            .collect()
    }

    fn paths(&self, add: &mut impl FnMut(&'static str, String)) {
        let room = self.room;
        let r = self.r;
        let reach = room.reach.reach_m;
        let width = (0.8f32).max(2.0 * r + 0.2);
        let steps = door_steps(room, &room.doors[0], width / 2.0);
        let path = Reached::new(room, &steps, |p| {
            room.floor.holds(p, width / 2.0) && room.clear_of_furniture(p, width / 2.0)
        });
        let near_robot = |rect: &Rect, by: f32| self.robot.near(r + by, |p| rect.distance(p));
        for (i, front) in self.fronts() {
            let f = &room.furniture[i];
            // The wide path comes close, and the robot gets to the front.
            if !path.near(width / 2.0 + 0.6, |p| front.distance(p)) || !near_robot(&front, reach) {
                add("P1", format!("no way to the front of {} {i}", f.name));
            }
        }
        for (d, door) in room.doors.iter().enumerate().skip(1) {
            let steps = door_steps(room, door, r);
            if !steps
                .iter()
                .any(|s| path.near(width / 2.0 + 0.3, |p| p.distance(*s)))
            {
                add("P1", format!("no way to door {d}"));
            }
        }
        for t in room.things.iter().filter(|t| on_floor(t.on)) {
            if !near_robot(&t.rect, reach) {
                add("P2", format!("{} out of reach", t.item));
            }
        }
        for g in room.garments.iter().filter(|g| on_floor(g.on)) {
            if !near_robot(&g.rect, reach) {
                add("P2", format!("{:?} out of reach", g.kind));
            }
        }
        for (h, home) in room.homes.iter().enumerate() {
            let used = room.things.iter().any(|t| t.belongs == h)
                || room.garments.iter().any(|g| g.belongs == h);
            let rect = Rect::new(home.at.xz(), home.yaw, home.half);
            if used && !near_robot(&rect, reach) {
                add("P2", format!("home {} out of reach", home.name));
            }
        }
        for (i, f) in room.furniture.iter().enumerate() {
            let Some(b) = f.built() else { continue };
            for m in b.moving.iter().filter(|m| m.reachable) {
                let at = f.rect.world(m.handle_at(0.0).xz());
                if !self.robot.near(r + reach, |p| p.distance(at)) {
                    add(
                        "P2",
                        format!("handle of {} {i}'s {} out of reach", f.name, m.name),
                    );
                }
            }
        }
        if room.floor.area() >= 7.0 {
            let half = (1.2f32).max(2.0 * r + 0.6) / 2.0;
            let s = room.floor.size / 2.0;
            let mut found = false;
            let mut x = -s.x + half;
            'outer: while x <= s.x - half {
                let mut z = -s.y + half;
                while z <= s.y - half {
                    let p = Vec2::new(x, z);
                    if room.floor.holds(p, half) && room.clear_of_furniture(p, half) {
                        found = true;
                        break 'outer;
                    }
                    z += 0.1;
                }
                x += 0.1;
            }
            if !found {
                add("P3", "no free circle to turn in".into());
            }
        }
        let gap_ok = |g: f32| g <= 0.03 + 1e-3 || g >= 2.0 * r + 0.05 - 1e-3;
        // Pieces on legs that a vacuum gets under, and hung ones, make no dust pockets.
        let fixed: Vec<usize> = (0..room.furniture.len())
            .filter(|&i| {
                let f = &room.furniture[i];
                standing(f) && !f.loose && f.base_m == 0.0 && f.under_m < 0.08
            })
            .collect();
        let grouped = |i: usize, j: usize| {
            let (a, b) = (&room.furniture[i], &room.furniture[j]);
            a.partner == Some(j)
                || b.partner == Some(i)
                || (a.partner.is_some() && a.partner == b.partner)
        };
        for (k, &i) in fixed.iter().enumerate() {
            let a = &room.furniture[i];
            for &j in &fixed[..k] {
                let b = &room.furniture[j];
                let closed = a.rect.meets(&b.rect, 0.03);
                let wide = !a.rect.meets(&b.rect, 2.0 * r + 0.05 - 1e-3);
                // Another piece between them fills the gap.
                let middle = (a.rect.at + b.rect.at) / 2.0;
                let filled = room
                    .furniture
                    .iter()
                    .enumerate()
                    .any(|(o, f)| o != i && o != j && standing(f) && f.rect.contains(middle));
                if closed || wide || filled || seated(a, b) || grouped(i, j) {
                    continue;
                }
                add(
                    "P5",
                    format!("{} and {} are too close for the robot", a.name, b.name),
                );
            }
            if a.wall_gap_m.is_none() {
                continue;
            }
            let gap = back_gap(&a.rect, self.walls());
            if !gap_ok(gap) {
                add(
                    "P5",
                    format!("{}'s back is {gap:.2} m from the wall", a.name),
                );
            }
            if a.height_m > 0.3 {
                for side in [-1.0, 1.0] {
                    let edge = a.rect.world(Vec2::new(side * a.rect.half.x, 0.0));
                    let out = (a.rect.world(Vec2::new(side, 0.0)) - a.rect.at).normalize();
                    let gap = (0..=46)
                        .map(|cm| cm as f32 / 100.0)
                        .find(|&d| !room.floor.holds(edge + out * d, 0.0))
                        .unwrap_or(1.0);
                    if (0.03 + 1e-3..0.45).contains(&gap) && !gap_ok(gap) {
                        add("P5", format!("{}'s side is {gap:.2} m from a wall", a.name));
                    }
                }
            }
        }
        for zone in &room.dirt_zones {
            if !on_floor(zone.on) {
                continue;
            }
            if !self.robot.near(r + 0.1, |p| zone.area.distance(p)) {
                add("P6", format!("dirt zone {} out of reach", zone.name));
            }
        }
    }

    fn furniture(&self, add: &mut impl FnMut(&'static str, String)) {
        let room = self.room;
        let recipe = &room.recipe;
        let named = |name: &str| -> Vec<(usize, &Furniture)> {
            room.furniture
                .iter()
                .enumerate()
                .filter(|(_, f)| f.name == name)
                .collect()
        };
        for item in &recipe.furniture {
            if item.p >= 1.0
                && item.with.is_empty()
                && item.without.is_empty()
                && named(&item.name).into_iter().next().is_none()
            {
                add("F1", format!("no {}", item.name));
            }
            if item.wall {
                let limit = if item.name == "sofa" { 0.10 } else { 0.03 };
                for (_, f) in named(&item.name) {
                    // A sofa may also stand out in the room, with a walkway behind.
                    let free = item.name == "sofa" && behind(room, &f.rect) >= 0.9 - 1e-3;
                    if wall_gap(&f.rect.grown(0.0), self.walls()) > limit + 1e-3
                        && back_gap(&f.rect, self.walls()) > limit + 1e-3
                        && !free
                    {
                        add("F2", format!("{} not against a wall", f.name));
                    }
                }
            }
        }
        if recipe.kitchen.is_some() {
            for name in ["sink", "hob", "fridge"] {
                if named(name).into_iter().next().is_none() {
                    add("F1", format!("no {name}"));
                }
            }
        }
        let tv = named("tv").into_iter().next();
        let sofa = named("sofa").into_iter().next();
        if let (Some((_, tv)), Some((_, sofa))) = (tv, sofa) {
            let turn = (tv.rect.yaw - sofa.rect.yaw).rem_euclid(std::f32::consts::TAU);
            if (turn - std::f32::consts::PI).abs() > 15f32.to_radians() {
                add("F3", "the sofa doesn't face the TV".into());
            }
            let d = tv.rect.half.x * 2.0 / 0.872;
            let eye = tv
                .rect
                .at
                .distance(sofa.rect.world(Vec2::new(0.0, sofa.rect.half.y)))
                + 0.45;
            if eye < 1.2 * d - 1e-3 || eye > 2.5 * d + 1e-3 {
                add(
                    "F3",
                    format!("TV of {:.0}\" seen from {eye:.1} m", d / 0.0254),
                );
            }
        }
        if let (Some((_, table)), Some((_, sofa))) =
            (named("coffee table").into_iter().next(), sofa)
        {
            let front = sofa.rect.world(Vec2::new(0.0, sofa.rect.half.y));
            let gap = table.rect.distance(front);
            let ratio = table.rect.half.x.max(table.rect.half.y) / sofa.rect.half.x;
            let off = (table.rect.at - front)
                .dot(turn(sofa.rect.yaw, Vec2::X))
                .abs();
            if !(0.35 - 0.01..=0.46 + 0.01).contains(&gap)
                || !(0.5 - 0.01..=0.7 + 0.01).contains(&ratio)
                || off > 0.1 + 1e-3
            {
                add(
                    "F4",
                    format!("coffee table {gap:.2} m from the sofa, {ratio:.2} of its width"),
                );
            }
        }
        for (i, bed) in named("bed") {
            let double = bed.rect.half.x * 2.0 > 1.3;
            if double && back_gap(&bed.rect, self.walls()) > 0.03 + 1e-3 {
                add("F6", "double bed's head not at a wall".into());
            }
            let side = (0.6f32).max(2.0 * self.r + 0.1) - 0.01;
            let foot = bed.rect.front(0.7 - 0.01);
            let clear = |z: &Rect| {
                z.samples(0.1).iter().all(|&p| room.floor.holds(p, -0.003))
                    && room
                        .furniture
                        .iter()
                        .enumerate()
                        .all(|(j, f)| j == i || !standing(f) || !f.rect.meets(z, -0.003))
            };
            let sides = [-1.0f32, 1.0].map(|s| {
                Rect::new(
                    bed.rect
                        .world(Vec2::new(s * (bed.rect.half.x + side / 2.0), 0.25)),
                    bed.rect.yaw,
                    Vec2::new(side / 2.0, bed.rect.half.y - 0.25),
                )
            });
            let free_sides = sides.iter().filter(|z| clear(z)).count();
            if !clear(&foot) || free_sides < if double { 2 } else { 1 } {
                add(
                    if double { "F6" } else { "C6" },
                    format!("no room beside the bed ({free_sides} sides)"),
                );
            }
            for (_, n) in named("nightstand") {
                let gap = n.rect.distance(bed.rect.at) - 0.0;
                let _ = gap;
                let near = n.rect.meets(&bed.rect, 0.10 + 1e-3);
                let top = n.base_m + n.height_m;
                let mattress = bed
                    .surfaces
                    .iter()
                    .find(|s| s.name == "bed")
                    .map_or(bed.height_m, |s| s.at.y);
                if near
                    && ((top - mattress).abs() > 0.10 + 1e-3
                        || back_gap(&n.rect, self.walls()) > 0.03 + 1e-3)
                {
                    add("F7", "nightstand not by the bed's head".into());
                }
            }
        }
        for name in ["dining table", "kitchen table"] {
            for (t, table) in named(name) {
                for chair in room
                    .furniture
                    .iter()
                    .filter(|c| c.loose && c.class == "chair" && c.rect.meets(&table.rect, 0.3))
                {
                    let out = (chair.rect.at - table.rect.at).normalize_or_zero();
                    let edge = table.rect.distance(chair.rect.at);
                    let _ = edge;
                    // From the table's edge toward the chair, 0.81 m.
                    let local = table.rect.local(chair.rect.at);
                    let axis =
                        if local.x.abs() / table.rect.half.x > local.y.abs() / table.rect.half.y {
                            Vec2::new(local.x.signum(), 0.0)
                        } else {
                            Vec2::new(0.0, local.y.signum())
                        };
                    let edge_m = if axis.x != 0.0 {
                        table.rect.half.x
                    } else {
                        table.rect.half.y
                    };
                    let behind = table.rect.world(
                        axis * (edge_m + 0.81 - 0.01)
                            + Vec2::new(local.x * axis.y.abs(), local.y * axis.x.abs()),
                    );
                    let _ = out;
                    let blocked =
                        room.furniture.iter().enumerate().any(|(j, f)| {
                            j != t && standing(f) && !f.loose && f.rect.contains(behind)
                        });
                    if !room.floor.holds(behind, -0.003) || blocked {
                        add("F8", format!("no room behind a chair at the {name}"));
                    }
                }
            }
        }
        if let Some(kitchen) = &recipe.kitchen {
            let _ = kitchen;
            let at = |name: &str| {
                named(name)
                    .into_iter()
                    .next()
                    .map(|(_, f)| f.rect.front(0.01).at)
            };
            if let (Some(sink), Some(hob), Some(fridge)) = (at("sink"), at("hob"), at("fridge")) {
                let legs = [
                    sink.distance(hob),
                    hob.distance(fridge),
                    fridge.distance(sink),
                ];
                let run: f32 = room
                    .furniture
                    .iter()
                    .filter(|f| f.base_m == 0.0 && f.wall_gap_m == Some(0.002))
                    .map(|f| f.rect.half.x * 2.0)
                    .sum();
                let one_wall = {
                    let walls: Vec<f32> = room
                        .furniture
                        .iter()
                        .filter(|f| f.base_m == 0.0 && f.wall_gap_m == Some(0.002))
                        .map(|f| f.rect.yaw.rem_euclid(std::f32::consts::TAU))
                        .collect();
                    walls.iter().all(|y| (y - walls[0]).abs() < 0.01)
                };
                let skip = one_wall && run < 3.0;
                if !skip
                    && (legs
                        .iter()
                        .any(|&l| !(1.22 - 0.01..=2.74 + 0.01).contains(&l))
                        || legs.iter().sum::<f32>() > 7.92)
                {
                    add(
                        "F9",
                        format!(
                            "work triangle {:.2} {:.2} {:.2} m",
                            legs[0], legs[1], legs[2]
                        ),
                    );
                }
            }
        }
        for (i, desk) in named("desk") {
            let zone = desk.rect.front(0.9 - 0.01);
            let blocked = room
                .furniture
                .iter()
                .enumerate()
                .any(|(j, f)| j != i && standing(f) && !f.loose && f.rect.meets(&zone, -0.003));
            if blocked
                || !zone
                    .samples(0.1)
                    .iter()
                    .all(|&p| room.floor.holds(p, -0.003))
            {
                add("F10", "no room for the desk chair".into());
            }
        }
        // C5: free floor in front of what opens, as deep as it opens and the robot is wide.
        for (i, f) in room.furniture.iter().enumerate() {
            let Some(b) = f.built() else { continue };
            if b.moving.is_empty() || f.base_m > 0.0 || f.loose {
                continue;
            }
            let zone = f.rect.front(b.travel_m + 2.0 * self.r + 0.1 - 0.01);
            let blocked = room.furniture.iter().enumerate().any(|(j, o)| {
                j != i
                    && standing(o)
                    && !o.loose
                    && o.under_m < f.height_m
                    && o.rect.meets(&zone, -0.003)
            });
            if blocked
                || !zone
                    .samples(0.1)
                    .iter()
                    .all(|&p| room.floor.holds(p, -0.003))
            {
                add("C5", format!("no room to open {} {i}", f.name));
            }
        }
    }

    fn mess(&self, add: &mut impl FnMut(&'static str, String)) {
        let room = self.room;
        let walls = self.walls();
        for t in &room.things {
            if on_floor(t.on) {
                self.floor_thing(&t.item, &t.rect, add);
            }
        }
        for g in &room.garments {
            if on_floor(g.on) {
                self.floor_thing(&format!("{:?}", g.kind), &g.rect, add);
            }
        }
        let _ = walls;
        // M2: things on the floor don't cut the robot off from what it must reach.
        let r = self.r;
        let steps = door_steps(room, &room.doors[0], r);
        let without = Reached::new(room, &steps, |p| {
            room.floor.holds(p, r) && room.clear_of_furniture(p, r)
        });
        let reach = room.reach.reach_m;
        for (i, front) in self.fronts() {
            if without.near(r + reach, |p| front.distance(p))
                && !self.robot.near(r + reach, |p| front.distance(p))
            {
                add(
                    "M2",
                    format!("things on the floor block {}", room.furniture[i].name),
                );
            }
        }
        let mut near_edge = 0;
        let mut on_tops = 0;
        for (k, t) in room.things.iter().enumerate() {
            if let Support::Furniture(f, s) = t.on
                && s != usize::MAX
            {
                on_tops += 1;
                let piece = &room.furniture[f];
                if !crate::furnish::surface_holds(piece, s, &t.rect, 0.0) {
                    add("M3", format!("{} {k} falls off {}", t.item, piece.name));
                } else if !crate::furnish::surface_holds(piece, s, &t.rect, 0.03) {
                    near_edge += 1;
                }
            }
            for (j, u) in room.things.iter().enumerate().take(k) {
                let same = t.on == u.on || (on_floor(t.on) && on_floor(u.on));
                let piled = room.pile_of(k) == room.pile_of(j);
                if same && !piled && t.rect.meets(&u.rect, -0.003) {
                    add("M4", format!("{} {k} and {} {j} overlap", t.item, u.item));
                }
            }
            if on_floor(t.on) {
                let height = self.objects.all[t.object].size().y;
                if room
                    .furniture
                    .iter()
                    .any(|f| standing(f) && f.under_m <= height && f.rect.meets(&t.rect, -0.003))
                {
                    add("M4", format!("{} {k} is in furniture", t.item));
                }
            }
            self.home_rules(t.belongs, self.objects.all[t.object].size(), &t.item, add);
        }
        if near_edge as f32 > 0.1 * on_tops as f32 + 1.0 {
            add(
                "M3",
                format!("{near_edge} of {on_tops} things near falling"),
            );
        }
        for g in &room.garments {
            let (size, _) = garment_size(g.kind);
            self.home_rules(
                g.belongs,
                Vec3::new(size.x, 0.1, size.y),
                &format!("{:?}", g.kind),
                add,
            );
        }
        for h in 0..room.homes.len() {
            if let Some(capacity) = room.homes[h].volume_m3
                && used_volume(room, self.objects, h) > 0.6 * capacity + 1e-6
            {
                add("M6", format!("{} is too full", room.homes[h].name));
            }
        }
        // M7: counts per item, as mess.csv has them for the level.
        let level = room.mess;
        let mut garments_range = (0usize, 0usize);
        for m in &room.recipe.mess {
            let (low, high) = mess_range(level, m.count);
            let low = if m.p >= 1.0 { low } else { 0 };
            if !m.garments.is_empty() {
                garments_range = (garments_range.0 + low, garments_range.1 + high);
                continue;
            }
            let n = room
                .things
                .iter()
                .filter(|t| t.mess && t.item == m.item)
                .count();
            if n < low || n > high {
                add("M7", format!("{n} {} for {low} to {high}", m.item));
            }
        }
        let garments = room.garments.iter().filter(|g| g.mess).count();
        if garments < garments_range.0 || garments > garments_range.1 {
            add(
                "M7",
                format!(
                    "{garments} clothes for {} to {}",
                    garments_range.0, garments_range.1
                ),
            );
        }
        if level == 0 && (room.mess_count() > 0 || !room.open.is_empty()) {
            add("M7", "a tidy room with things out or doors open".into());
        }
        let floor_area = room.floor.area();
        let mut total_g = 0.0;
        for zone in &room.dirt_zones {
            total_g += zone.grams_per_m2 * zone.area_m2;
            if zone.grams_per_m2 < zone.allowed.0 - 1e-3
                || zone.grams_per_m2 > zone.allowed.1 + 1e-3
            {
                add(
                    "M8",
                    format!("{:.1} g/m² at {}", zone.grams_per_m2, zone.name),
                );
            }
        }
        if total_g > room.recipe.max_mean_g_m2 * floor_area + 1e-3 {
            add(
                "M8",
                format!("{total_g:.1} g of dirt on {floor_area:.1} m²"),
            );
        }
        let loose = room.things.iter().filter(|t| t.mess).count() + garments;
        let elsewhere = room
            .things
            .iter()
            .filter(|t| {
                t.mess
                    && room
                        .homes
                        .get(t.belongs)
                        .is_some_and(|h| h.name == "to the kitchen")
            })
            .count();
        if loose > 0 && elsewhere as f32 > 0.6 * loose as f32 + 1e-3 {
            add(
                "M9",
                format!("{elsewhere} of {loose} things belong in another room"),
            );
        }
    }

    /// M1 for a thing or a heap of clothes on the floor.
    fn floor_thing(&self, what: &str, rect: &Rect, add: &mut impl FnMut(&'static str, String)) {
        let walls = self.walls();
        for (d, door) in self.room.doors.iter().enumerate() {
            let wall = walls[door.wall];
            let frame = Wall {
                from: wall.at(door.along_m - door.width_m / 2.0),
                to: wall.at(door.along_m + door.width_m / 2.0),
            };
            let close = rect
                .corners()
                .iter()
                .chain([&rect.at])
                .any(|&p| frame.distance(p) < 0.6 - 1e-3);
            if close || door.sweep(walls).is_some_and(|s| s.meets(rect)) {
                add("M1", format!("{what} by door {d}"));
            }
        }
    }

    /// M5 and F11 for something that belongs in a home.
    fn home_rules(
        &self,
        belongs: usize,
        size: Vec3,
        what: &str,
        add: &mut impl FnMut(&'static str, String),
    ) {
        let Some(home) = self.room.homes.get(belongs) else {
            add("F11", format!("{what} has no home"));
            return;
        };
        if !home.reachable {
            add("M5", format!("{what}'s home {} is out of reach", home.name));
        }
        if !home.takes(size) {
            add("M5", format!("{what} doesn't fit in {}", home.name));
        }
    }

    fn robot_rules(&self, add: &mut impl FnMut(&'static str, String)) {
        let room = self.room;
        let band = room.reach.band_m;
        for (h, home) in room.homes.iter().enumerate() {
            let used = room.things.iter().any(|t| t.belongs == h && t.mess)
                || room.garments.iter().any(|g| g.belongs == h);
            if used && (!home.reachable || home.at.y > band.1 + 1e-3) {
                add("R1", format!("{} at {:.2} m", home.name, home.at.y));
            }
            // R2: a home behind a door or drawer needs a handle that the robot can use.
            if used
                && let Some((f, s)) = home.on
                && let Some(part) = room.furniture[f].surfaces.get(s).and_then(|s| s.behind)
                && room.furniture[f]
                    .built()
                    .is_some_and(|b| !b.moving[part].reachable)
            {
                add(
                    "R2",
                    format!("{}'s handle out of reach", room.furniture[f].name),
                );
            }
        }
        for open in &room.open {
            if let Some(f) = open.furniture
                && let Some(b) = room.furniture[f].built()
            {
                let m = &b.moving[open.part];
                if !m.reachable {
                    add(
                        "R2",
                        format!(
                            "{} {f}'s {} is open out of reach",
                            room.furniture[f].name, m.name
                        ),
                    );
                }
                if m.force_n > room.reach.push_n + 1e-3 {
                    add("R3", format!("{} needs {:.0} N", m.name, m.force_n));
                }
                if let Motion::Slide { .. } = m.motion
                    && open.by > m.limits.1 + 1e-4
                {
                    add("R2", format!("{} open past its stop", m.name));
                }
            }
        }
        for (d, door) in room.doors.iter().enumerate() {
            if let Some(leaf) = &door.leaf
                && leaf.force_n > room.reach.push_n + 1e-3
            {
                add("R3", format!("door {d} needs {:.0} N", leaf.force_n));
            }
        }
    }
}

/// Distance from a footprint to the nearest wall.
fn wall_gap(rect: &Rect, walls: &[Wall]) -> f32 {
    walls
        .iter()
        .map(|w| {
            rect.corners()
                .iter()
                .map(|&c| w.distance(c))
                .fold(f32::INFINITY, f32::min)
        })
        .fold(f32::INFINITY, f32::min)
}

/// Distance from the middle of a footprint's back to the nearest wall.
fn back_gap(rect: &Rect, walls: &[Wall]) -> f32 {
    let back = rect.world(Vec2::new(0.0, -rect.half.y));
    walls
        .iter()
        .map(|w| w.distance(back))
        .fold(f32::INFINITY, f32::min)
}

/// How far the floor goes on behind a piece.
fn behind(room: &Interior, rect: &Rect) -> f32 {
    let back = rect.world(Vec2::new(0.0, -rect.half.y));
    let out = (rect.world(Vec2::NEG_Y) - rect.at).normalize();
    (1..=150)
        .map(|k| k as f32 * 0.01)
        .find(|&d| !room.floor.holds(back + out * d, 0.0))
        .unwrap_or(1.5)
}

/// A chair at its table, which may stand partly under it.
fn seated(a: &Furniture, b: &Furniture) -> bool {
    let chair = |f: &Furniture| f.loose || f.class == "chair";
    let table = |f: &Furniture| f.name.contains("table") || f.name == "desk";
    (chair(a) && table(b)) || (chair(b) && table(a))
}

/// A piece standing on another, such as a TV on its bench, or under it, such as drawers under a
/// desk.
fn on_top(a: &Furniture, b: &Furniture) -> bool {
    let up = |f: &Furniture| f.base_m > 0.0 && f.base_m < 1.0;
    let under = |f: &Furniture, over: &Furniture| f.base_m + f.height_m <= over.under_m + 0.01;
    up(a) || up(b) || under(a, b) || under(b, a)
}

fn standing_or_hung(f: &Furniture) -> bool {
    !f.is_mat()
}
