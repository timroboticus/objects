//! Dirt on floors, rugs and surfaces.

use super::*;

pub(super) const DIRT_CELL_M: f32 = 0.1;

impl Maker<'_> {
    /// Dirt in squares of `DIRT_CELL_M` that the engine scatters specks in, each square wholly
    /// where dirt can lie.
    pub(super) fn dirt(&mut self) {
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
    pub(super) fn dirt_squares(&self, area: &Rect, on: Support) -> Vec<Vec2> {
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
    pub(super) fn dirt_ok(&self, at: Vec2, on: Support) -> bool {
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
    pub(super) fn areas(&self, area: &Area) -> Vec<(Rect, Support, f32)> {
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
