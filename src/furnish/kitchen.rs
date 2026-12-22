//! Kitchens: counters, runs of cabinets and the work triangle.

use super::*;

impl Maker<'_> {
    pub(super) fn kitchen(&mut self, spec: &crate::recipe::Kitchen) -> Option<()> {
        let placed = self.counters(spec)?;
        if self.rng.random_bool(f64::from(spec.wall_cabinets)) {
            self.wall_cabinets(&placed, &spec.fittings);
        }
        Some(())
    }

    /// The run of kitchen modules, from the first wall and shape that work.
    pub(super) fn counters(&mut self, spec: &crate::recipe::Kitchen) -> Option<Vec<usize>> {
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
    pub(super) fn one_wall(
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
    pub(super) fn lay_run(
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
    pub(super) fn triangle_ok(&self, placed: &[usize]) -> bool {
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
    pub(super) fn wall_cabinets(&mut self, under: &[usize], fittings: &Fittings) {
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

    pub(super) fn module(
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
