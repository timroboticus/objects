//! Where things belong, the state of furniture, and things put away.

use super::*;

impl Maker<'_> {
    /// Homes from the furniture that is one.
    pub(super) fn homes(&mut self) {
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
    pub(super) fn object_home(&mut self, i: usize, o: usize, name: &str) {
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
    pub(super) fn furniture_state(&mut self) {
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
    pub(super) fn homes_named(&self, name: &str) -> Vec<usize> {
        let homes = &self.room.homes;
        (0..homes.len())
            .filter(|&h| homes[h].name == name && homes[h].reachable)
            .collect()
    }

    pub(super) fn decor(&mut self) -> Option<()> {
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
    pub(super) fn put_at_home(&mut self, object: usize, home: usize) {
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
    pub(super) fn pose_on(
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
    pub(super) fn thing(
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
    pub(super) fn on_pile(
        &mut self,
        object: usize,
        item: &str,
        most: u8,
        home: usize,
    ) -> Option<Thing> {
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
    pub(super) fn home_for(
        &mut self,
        homes: &[(f32, String)],
        size: Vec3,
        volume: f32,
    ) -> Option<usize> {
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
    pub(super) fn tray(&mut self) -> Option<usize> {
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
