//! Furniture placed by other furniture: along walls, beside beds, chairs at tables.

use super::*;

impl Maker<'_> {
    /// Where along a wall a piece this wide goes: anywhere, in a corner, or against a piece
    /// that stands there already, so that gaps are either closed or wide enough for the robot
    /// (P5).
    pub(super) fn along_wall(&mut self, w: usize, width: f32) -> f32 {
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
    pub(super) fn wall_ahead(&self, from: Vec2, dir: Vec2) -> Option<(usize, f32, f32)> {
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

    pub(super) fn bed_sides(&self, i: usize) -> Vec<Rect> {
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

    pub(super) fn bed_fits(&self, i: usize) -> bool {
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

    pub(super) fn bed_keep(&mut self, i: usize) {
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
    pub(super) fn table_sides(&self, t: &Rect) -> Vec<(usize, Vec2, Rect)> {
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

    pub(super) fn table_keep(&mut self, i: usize) {
        let t = self.room.furniture[i].rect;
        for (_, _, rect) in self.table_sides(&t) {
            self.keep.push((Keep::Rect(rect), Some(i)));
        }
    }

    /// Chairs around a table, on each side with room behind, 0.6 of edge per seat (F8).
    pub(super) fn chairs(&mut self, item: &Item, make: &Make, table: usize) -> Option<usize> {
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
}
