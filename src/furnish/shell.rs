//! The room itself: its shape, ceiling, doors, windows and the wall kept free.

use super::*;

impl Maker<'_> {
    pub(super) fn shape(&mut self) -> Option<()> {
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

    pub(super) fn ceiling(&mut self) {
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

    pub(super) fn doors(&mut self) -> Option<()> {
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

    pub(super) fn leaf(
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

    pub(super) fn keep_door(&mut self, door: &Door) {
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

    pub(super) fn wall_space(&mut self) -> Option<()> {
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

    pub(super) fn windows(&mut self) -> Option<()> {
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
}
