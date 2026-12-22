//! Furniture of the recipe: choosing, making and placing each item.

use super::*;

impl Maker<'_> {
    pub(super) fn item(&mut self, index: usize) -> Option<()> {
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
    pub(super) fn facing_mate(&mut self, index: usize) -> Option<usize> {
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
    pub(super) fn pair(&mut self, first: usize, second: usize) -> Option<()> {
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
    pub(super) fn make(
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
    pub(super) fn screen_inches(&mut self, inches: (f32, f32, f32)) -> f32 {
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

    pub(super) fn spot(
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

    pub(super) fn place(&mut self, item: &Item, index: usize, k: usize) -> Option<usize> {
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
}
