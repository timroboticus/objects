//! Things out of place, knocked over, and clothes.

use super::*;

impl Maker<'_> {
    pub(super) fn mess(&mut self) -> Option<()> {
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

    pub(super) fn can_lie(&self, lies: &Lies) -> bool {
        match lies {
            Lies::On(name) | Lies::Near(name, _) => !self.named(name).is_empty(),
            Lies::Rug => self.room.furniture.iter().any(|f| f.is_mat()),
            Lies::ChairBack => self.room.furniture.iter().any(|f| f.class == "chair"),
            Lies::NearDoor(_) | Lies::Floor => true,
        }
    }

    /// A thing or two knocked over in a very messy room.
    pub(super) fn knock_over(&mut self) {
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
    pub(super) fn where_lies(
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
    pub(super) fn on_object(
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

    pub(super) fn garment(&mut self, mess: &Mess, kind: GarmentKind) -> Option<()> {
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

    pub(super) fn garment_spot(
        &mut self,
        lies: &Lies,
        size: Vec2,
    ) -> Option<(Vec3, Support, Draped)> {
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
pub(super) const CLOTH_SPREAD_M: f32 = 0.12;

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
