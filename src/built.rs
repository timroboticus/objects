//! Furniture built from panels: carcasses, doors on hinges, drawers on runners, lids and flaps.
//! Each moving part hangs on a real joint at the edge where its hinge or runner is, with the
//! material, friction, damping and end stops of the real piece (root ADR 0025).

use std::f32::consts::FRAC_PI_2;

use bevy::prelude::*;
use engine::prelude::*;
use serde::Deserialize;

use crate::interior::{Rect, Surface};

/// Panel thickness of chipboard furniture.
pub const BOARD_M: f32 = 0.018;
/// Gap between a drawer's side and the carcass, where the runner is.
const RUNNER_GAP_M: f32 = 0.006;

/// What a panel is made of.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
pub enum Stuff {
    Chipboard,
    Oak,
    Steel,
    Plastic,
    /// Upholstery over foam.
    Foam,
    Ceramic,
    /// Hollow-core door leaf: two thin boards over a paper honeycomb.
    HollowCore,
    Rubber,
    /// Wet-process fibreboard, as in drawer bottoms and cabinet backs.
    Hardboard,
}

impl Stuff {
    pub fn spec(self) -> MaterialSpec {
        // Density, friction, tensile strength (MPa), impact strength (kJ/m²).
        let (id, density, friction, tensile, impact) = match self {
            Stuff::Chipboard => ("chipboard", 650.0, 0.4, 12.0, 3.0),
            Stuff::Oak => ("oak", 700.0, 0.5, 90.0, 60.0),
            Stuff::Steel => ("steel", 7850.0, 0.4, 400.0, 200.0),
            Stuff::Plastic => ("polypropylene", 905.0, 0.35, 30.0, 40.0),
            Stuff::Foam => ("upholstered foam", 60.0, 0.8, 0.2, 5.0),
            Stuff::Ceramic => ("porcelain", 2400.0, 0.5, 40.0, 2.0),
            Stuff::HollowCore => ("hollow-core door", 200.0, 0.4, 10.0, 5.0),
            Stuff::Rubber => ("rubber", 1200.0, 0.9, 15.0, 50.0),
            // EN 622-2: 900 kg/m³ or more; bending strength about 30 MPa.
            Stuff::Hardboard => ("hardboard", 950.0, 0.4, 30.0, 4.0),
        };
        MaterialSpec {
            id: id.into(),
            density_kg_m3: density,
            friction,
            restitution: 0.1,
            roughness: None,
            strength: Some(engine::prelude::Strength {
                tensile_mpa: tensile,
                impact_kj_m2: impact,
                ..default()
            }),
            source: "estimate".into(),
            ..default()
        }
    }
}

/// A box of a piece, in the frame of the body that it belongs to.
#[derive(Clone, Debug, PartialEq)]
pub struct Panel {
    pub name: String,
    pub center: Vec3,
    pub size: Vec3,
    pub stuff: Stuff,
    pub color: Color,
}

impl Panel {
    fn new(name: &str, center: Vec3, size: Vec3, stuff: Stuff, color: Color) -> Self {
        Self {
            name: name.into(),
            center,
            size,
            stuff,
            color,
        }
    }

    pub fn mass_kg(&self) -> f32 {
        self.size.element_product() * self.stuff.spec().density_kg_m3
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Motion {
    /// Turns about `axis` through the part's origin; positive angles open it.
    Hinge { axis: Vec3 },
    /// Moves along `axis`; positive distances open it.
    Slide { axis: Vec3 },
}

/// A door, drawer, flap or lid.
#[derive(Clone, Debug, PartialEq)]
pub struct Moving {
    pub name: String,
    pub motion: Motion,
    /// Where its hinge axis or closed position is, in the piece's frame.
    pub origin: Vec3,
    /// In its own frame, whose origin is `origin`.
    pub panels: Vec<Panel>,
    /// Middle of its handle, or of the edge one pulls, in its own frame.
    pub handle: Vec3,
    /// Closed and fully open, rad or m.
    pub limits: (f32, f32),
    /// Dry friction of its hinges or runners: N·m or N.
    pub friction: f32,
    pub damping: f32,
    /// To open it at the handle, latches and seals included.
    pub force_n: f32,
    /// A catch, magnet or seal holds it shut until pulled at the handle with this force.
    pub catch_n: f32,
    /// Springs or soft-close pull it shut near the end; not simulated yet.
    pub closes_by_itself: bool,
    /// Can only be used by a robot that reaches this high; set by the generator.
    pub reachable: bool,
}

impl Moving {
    pub fn mass_kg(&self) -> f32 {
        self.panels.iter().map(Panel::mass_kg).sum()
    }

    /// Its pose relative to the piece when opened by `by`.
    pub fn pose(&self, by: f32) -> Transform {
        let at = Transform::from_translation(self.origin);
        match self.motion {
            Motion::Hinge { axis } => at.with_rotation(Quat::from_axis_angle(axis, by)),
            Motion::Slide { axis } => at.with_translation(self.origin + axis * by),
        }
    }

    /// Handle in the piece's frame when opened by `by`.
    pub fn handle_at(&self, by: f32) -> Vec3 {
        self.pose(by).transform_point(self.handle)
    }

    /// The floor that it covers outside its piece when opened by `by`, if it is low enough to
    /// stand in the way.
    pub fn footprint(&self, by: f32, piece: &Rect) -> Option<Rect> {
        let pose = self.pose(by);
        let mut low = Vec3::INFINITY;
        let mut high = Vec3::NEG_INFINITY;
        for panel in &self.panels {
            for i in 0..8 {
                let sign = |bit: u32| if i & bit == 0 { -0.5 } else { 0.5 };
                let corner = panel.center + panel.size * Vec3::new(sign(1), sign(2), sign(4));
                let p = pose.transform_point(corner);
                (low, high) = (low.min(p), high.max(p));
            }
        }
        // Only what sticks out of the front counts; the rest is inside the piece's footprint.
        let front = piece.half.y;
        if high.z <= front + 0.01 || low.y > 1.2 {
            return None;
        }
        let low_z = low.z.max(front);
        let middle = Vec2::new((low.x + high.x) / 2.0, (low_z + high.z) / 2.0);
        let half = Vec2::new((high.x - low.x) / 2.0, (high.z - low_z) / 2.0);
        Some(Rect::new(piece.world(middle), piece.yaw, half))
    }
}

/// Furniture of panels, in its own frame: on the floor (y = 0) around its middle, its front +z.
#[derive(Clone, Debug, PartialEq)]
pub struct Built {
    /// Welded together, standing still.
    pub panels: Vec<Panel>,
    pub moving: Vec<Moving>,
    pub surfaces: Vec<Surface>,
    /// Width, height, depth.
    pub size: Vec3,
    /// Clear height under it.
    pub under_m: f32,
    /// Free floor needed in front of it to open everything and stand there (C5), given the
    /// robot's radius later.
    pub travel_m: f32,
}

impl Built {
    pub fn mass_kg(&self) -> f32 {
        self.panels.iter().map(Panel::mass_kg).sum::<f32>()
            + self.moving.iter().map(Moving::mass_kg).sum::<f32>()
    }

    /// A body tree at `pose`: welded to the world, or free (`loose`).
    pub fn body(&self, name: &str, pose: Transform, loose: bool, open: &[(usize, f32)]) -> BodyDef {
        let joint = if loose {
            JointDef::Free
        } else {
            JointDef::Fixed
        };
        let mut root = BodyDef::new(name, joint).at(pose);
        // MuJoCo wants every geom of a tree named differently.
        let named = |body: &str, panels: &[Panel]| -> Vec<GeomDef> {
            let numbered = panels.iter().enumerate();
            let one = |(k, p): (usize, &Panel)| GeomDef {
                name: format!("{body} {k} {}", p.name),
                ..geom(p)
            };
            numbered.map(one).collect()
        };
        root.geoms.extend(named(name, &self.panels));
        for (i, part) in self.moving.iter().enumerate() {
            let start = open
                .iter()
                .find(|(p, _)| *p == i)
                .map_or(part.limits.0, |o| o.1);
            let joint = match part.motion {
                Motion::Hinge { axis } => JointDef::Hinge {
                    axis,
                    armature: 0.0,
                    damping: part.damping,
                    frictionloss: part.friction,
                    limits_rad: Some(part.limits),
                    start_rad: start,
                },
                Motion::Slide { axis } => JointDef::Slide {
                    axis,
                    damping: part.damping,
                    frictionloss: part.friction,
                    spring_n_per_m: 0.0,
                    limits_m: Some(part.limits),
                    start_m: start,
                },
            };
            let mut body =
                BodyDef::new(&part.name, joint).at(Transform::from_translation(part.origin));
            body.geoms.extend(named(&part.name, &part.panels));
            root.children.push(body);
        }
        root
    }
}

pub(crate) fn geom(panel: &Panel) -> GeomDef {
    GeomDef::solid(
        panel.name.clone(),
        Shape::Box(panel.size),
        panel.stuff.spec(),
    )
    .at(Transform::from_translation(panel.center))
    .colored(panel.color)
}

/// What a row of a cabinet holds, from the bottom up.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub enum Row {
    /// Side by side.
    Drawers(u8),
    /// One opens to the left, two from the middle.
    Doors(u8),
    /// An open shelf.
    Open,
    /// Open cubes side by side.
    Cubes(u8),
    /// A door hinged at its bottom edge that opens down.
    Flap,
}

/// How a cabinet's fronts behave, from the spec's section 7.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Fittings {
    /// Of a drawer, m.
    pub travel_m: f32,
    /// Of hinged doors, degrees.
    pub door_deg: f32,
    /// Friction coefficient of the drawer runners: 0.05-0.08 ball bearings, 0.15-0.25 rollers.
    pub runner_mu: f32,
    pub soft_close: bool,
    /// Extra force of a latch, magnet or seal, N.
    pub catch_n: f32,
    pub handle_height_m: Option<f32>,
}

impl Default for Fittings {
    fn default() -> Self {
        Self {
            travel_m: 0.35,
            door_deg: 110.0,
            runner_mu: 0.06,
            soft_close: false,
            catch_n: 3.0,
            handle_height_m: None,
        }
    }
}

/// A box of panels with fronts.
#[derive(Clone, Debug, PartialEq)]
pub struct Cabinet {
    pub size: Vec3,
    /// Height of the toe kick or legs under the carcass.
    pub plinth_m: f32,
    /// Legs instead of a toe kick, so a vacuum gets under it.
    pub legs: bool,
    /// Rows from the bottom up, each with its share of the height.
    pub rows: Vec<(Row, f32)>,
    pub color: Color,
    pub front_color: Color,
    pub fittings: Fittings,
    /// Doors stay shut: too high for anyone to use them here.
    pub fixed_fronts: bool,
    /// The top is a surface to put things on.
    pub top_surface: bool,
    pub back: bool,
}

const HANDLE: Color = Color::srgb(0.75, 0.75, 0.78);

fn handle_bar(center: Vec3, upright: bool) -> Panel {
    let size = if upright {
        Vec3::new(0.012, 0.128, 0.03)
    } else {
        Vec3::new(0.128, 0.012, 0.03)
    };
    Panel::new(
        "handle",
        center + Vec3::Z * 0.015,
        size,
        Stuff::Steel,
        HANDLE,
    )
}

impl Cabinet {
    pub fn build(&self) -> Built {
        let (w, h, d) = (self.size.x, self.size.y, self.size.z);
        let t = BOARD_M;
        let body = self.color;
        let mut panels = Vec::new();
        let mut moving = Vec::new();
        let mut surfaces = Vec::new();
        let depth = d - t;
        let back_z = -d / 2.0;
        let mid_z = back_z + depth / 2.0;
        let bottom = self.plinth_m;
        // On a plinth the sides go down to the floor and stand on it with the kick board; on legs
        // they end above.
        let foot = if self.legs { bottom } else { 0.0 };
        for side in [-1.0, 1.0] {
            let center = Vec3::new(side * (w / 2.0 - t / 2.0), foot + (h - foot) / 2.0, mid_z);
            panels.push(Panel::new(
                "side",
                center,
                Vec3::new(t, h - foot, depth),
                Stuff::Chipboard,
                body,
            ));
        }
        let inner_w = w - 2.0 * t;
        let board = |name: &str, y: f32| {
            Panel::new(
                name,
                Vec3::new(0.0, y, mid_z),
                Vec3::new(inner_w, t, depth),
                Stuff::Chipboard,
                body,
            )
        };
        panels.push(board("bottom", bottom + t / 2.0));
        panels.push(board("top", h - t / 2.0));
        if self.back {
            panels.push(Panel::new(
                "back",
                Vec3::new(0.0, bottom + (h - bottom) / 2.0, back_z + 0.003),
                Vec3::new(inner_w, h - bottom - 2.0 * t, 0.006),
                Stuff::Chipboard,
                body,
            ));
        }
        if bottom > 0.0 {
            if self.legs {
                for (sx, sz) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                    let at = Vec3::new(
                        sx * (w / 2.0 - 0.03),
                        bottom / 2.0,
                        mid_z + sz * (depth / 2.0 - 0.03),
                    );
                    panels.push(Panel::new(
                        "leg",
                        at,
                        Vec3::new(0.03, bottom, 0.03),
                        Stuff::Oak,
                        body,
                    ));
                }
            } else {
                panels.push(Panel::new(
                    "plinth",
                    Vec3::new(0.0, bottom / 2.0, d / 2.0 - 0.06 - t / 2.0),
                    Vec3::new(inner_w, bottom, t),
                    Stuff::Chipboard,
                    body,
                ));
            }
        }
        let inside_low = bottom + t;
        let inside_high = h - t;
        let total: f32 = self.rows.iter().map(|r| r.1).sum();
        let mut y0 = inside_low;
        let front_z = d / 2.0 - t / 2.0;
        let fit = self.fittings;
        for (row_index, (row, share)) in self.rows.iter().enumerate() {
            let rh = (inside_high - inside_low) * share / total;
            let y1 = y0 + rh;
            if row_index + 1 < self.rows.len() {
                panels.push(board("shelf", y1 - t / 2.0));
            }
            let clear = rh - t;
            let shelf_y = y0;
            let shelf = |name: &str, x: f32, half_w: f32, behind: Option<usize>| Surface {
                name: name.into(),
                at: Vec3::new(x, shelf_y, mid_z),
                half: Vec2::new(half_w - 0.01, depth / 2.0 - 0.02),
                clear_m: clear,
                behind,
            };
            match row {
                Row::Open => surfaces.push(shelf("shelf", 0.0, inner_w / 2.0, None)),
                Row::Cubes(n) => {
                    let n = f32::from(*n);
                    let cube = (inner_w - (n - 1.0) * t) / n;
                    for i in 0..n as usize {
                        let x = -inner_w / 2.0 + cube / 2.0 + i as f32 * (cube + t);
                        if i > 0 {
                            let at = Vec3::new(x - cube / 2.0 - t / 2.0, y0 + clear / 2.0, mid_z);
                            panels.push(Panel::new(
                                "divider",
                                at,
                                Vec3::new(t, clear, depth),
                                Stuff::Chipboard,
                                body,
                            ));
                        }
                        surfaces.push(shelf("cube", x, cube / 2.0, None));
                    }
                }
                Row::Drawers(n) => {
                    let n = f32::from(*n);
                    let fw = (w - 0.004 * (n + 1.0)) / n;
                    let box_w = (inner_w - (n - 1.0) * t) / n - 2.0 * RUNNER_GAP_M;
                    let box_d = (depth - 0.03).min(0.5);
                    let travel = fit.travel_m.min(box_d - 0.05);
                    for i in 0..n as usize {
                        let x = -w / 2.0 + 0.004 + fw / 2.0 + i as f32 * (fw + 0.004);
                        let inner_x = -inner_w / 2.0
                            + (box_w + 2.0 * RUNNER_GAP_M) / 2.0
                            + i as f32 * (box_w + 2.0 * RUNNER_GAP_M + t);
                        if i > 0 {
                            let at = Vec3::new(
                                inner_x - box_w / 2.0 - RUNNER_GAP_M - t / 2.0,
                                y0 + clear / 2.0,
                                mid_z,
                            );
                            panels.push(Panel::new(
                                "divider",
                                at,
                                Vec3::new(t, clear, depth),
                                Stuff::Chipboard,
                                body,
                            ));
                        }
                        let origin = Vec3::new(x, y0 + rh / 2.0 - t / 2.0, front_z);
                        let side_h = (clear - 0.03).max(0.05);
                        let box_y = -rh / 2.0 + t / 2.0 + side_h / 2.0 + 0.005;
                        let local = |dx: f32, dz: f32| Vec3::new(inner_x - x + dx, box_y, dz);
                        let mut parts = vec![Panel::new(
                            "front",
                            Vec3::ZERO,
                            Vec3::new(fw, rh - 0.004, t),
                            Stuff::Chipboard,
                            self.front_color,
                        )];
                        // Drawer boxes: 12 mm sides, a 3 mm hardboard bottom and an 8 mm back.
                        let bottom_y = box_y - side_h / 2.0 + 0.0015;
                        parts.push(Panel::new(
                            "drawer bottom",
                            Vec3::new(inner_x - x, bottom_y, -t / 2.0 - box_d / 2.0),
                            Vec3::new(box_w, 0.003, box_d),
                            Stuff::Hardboard,
                            body,
                        ));
                        for s in [-1.0, 1.0] {
                            parts.push(Panel::new(
                                "drawer side",
                                local(s * (box_w / 2.0 - 0.006), -t / 2.0 - box_d / 2.0),
                                Vec3::new(0.012, side_h, box_d),
                                Stuff::Chipboard,
                                body,
                            ));
                            // The runner on the carcass, against the drawer's side.
                            let rx = inner_x + s * (box_w / 2.0 + RUNNER_GAP_M / 2.0);
                            panels.push(Panel::new(
                                "runner",
                                Vec3::new(
                                    rx,
                                    y0 + rh / 2.0 - t / 2.0 + box_y,
                                    front_z - t / 2.0 - box_d / 2.0,
                                ),
                                Vec3::new(RUNNER_GAP_M - 0.001, 0.035, box_d),
                                Stuff::Steel,
                                HANDLE,
                            ));
                        }
                        parts.push(Panel::new(
                            "drawer back",
                            local(0.0, -t / 2.0 - box_d + 0.004),
                            Vec3::new(box_w - 0.024, side_h, 0.008),
                            Stuff::Hardboard,
                            body,
                        ));
                        let handle = Vec3::new(0.0, (rh / 2.0 - 0.05).max(0.0), t / 2.0);
                        parts.push(handle_bar(handle, false));
                        let mass: f32 = parts.iter().map(Panel::mass_kg).sum();
                        let friction = fit.runner_mu * mass * 9.81;
                        let index = moving.len();
                        moving.push(Moving {
                            name: format!("drawer {index}"),
                            motion: Motion::Slide { axis: Vec3::Z },
                            origin,
                            panels: parts,
                            handle: handle + Vec3::Z * 0.03,
                            limits: (0.0, travel),
                            friction,
                            damping: 3.0,
                            force_n: 1.3 * friction + fit.catch_n,
                            catch_n: fit.catch_n,
                            closes_by_itself: fit.soft_close,
                            reachable: true,
                        });
                        surfaces.push(Surface {
                            name: "drawer".into(),
                            at: Vec3::new(
                                inner_x,
                                y0 + rh / 2.0 - t / 2.0 + bottom_y + 0.0015,
                                front_z - t / 2.0 - box_d / 2.0,
                            ),
                            half: Vec2::new(box_w / 2.0 - 0.02, box_d / 2.0 - 0.02),
                            clear_m: side_h - 0.01,
                            behind: Some(index),
                        });
                    }
                }
                Row::Doors(n) => {
                    let first = moving.len();
                    let sides: &[f32] = if *n >= 2 { &[-1.0, 1.0] } else { &[-1.0] };
                    let dw = (w - 0.004 * (sides.len() as f32 + 1.0)) / sides.len() as f32;
                    let fh = rh - 0.004;
                    for &side in sides {
                        // Hinge at the outer edge; the leaf reaches towards the middle.
                        let origin =
                            Vec3::new(side * (w / 2.0 - 0.002), y0 + rh / 2.0 - t / 2.0, front_z);
                        let leaf_x = -side * dw / 2.0;
                        let mut parts = vec![Panel::new(
                            "door",
                            Vec3::new(leaf_x, 0.0, 0.0),
                            Vec3::new(dw, fh, t),
                            Stuff::Chipboard,
                            self.front_color,
                        )];
                        let handle_y = match fit.handle_height_m {
                            Some(at) => (at - origin.y).clamp(-fh / 2.0 + 0.07, fh / 2.0 - 0.07),
                            None => 0.0,
                        };
                        let handle = Vec3::new(-side * (dw - 0.04), handle_y, t / 2.0);
                        parts.push(handle_bar(handle, true));
                        let index = moving.len();
                        moving.push(Moving {
                            name: format!("door {index}"),
                            // The left door turns about −Y so that positive angles open it.
                            motion: Motion::Hinge {
                                axis: Vec3::Y * side,
                            },
                            origin,
                            panels: parts,
                            handle: handle + Vec3::Z * 0.03,
                            limits: (0.0, fit.door_deg.to_radians()),
                            friction: 0.08,
                            damping: 0.05,
                            force_n: fit.catch_n + 2.0,
                            catch_n: fit.catch_n,
                            closes_by_itself: fit.soft_close,
                            reachable: true,
                        });
                    }
                    surfaces.push(shelf("behind door", 0.0, inner_w / 2.0, Some(first)));
                }
                Row::Flap => {
                    // Fronts cover half the board under them, like the doors and drawers.
                    let origin = Vec3::new(0.0, y0 - t / 2.0 + 0.002, front_z);
                    let fh = rh - 0.004;
                    let handle = Vec3::new(0.0, fh - 0.05, t / 2.0);
                    let parts = vec![
                        Panel::new(
                            "flap",
                            Vec3::new(0.0, fh / 2.0, 0.0),
                            Vec3::new(w - 0.008, fh, t),
                            Stuff::Chipboard,
                            self.front_color,
                        ),
                        handle_bar(handle, false),
                    ];
                    let mass: f32 = parts.iter().map(Panel::mass_kg).sum();
                    let index = moving.len();
                    moving.push(Moving {
                        name: format!("flap {index}"),
                        motion: Motion::Hinge { axis: Vec3::X },
                        origin,
                        panels: parts,
                        handle: handle + Vec3::Z * 0.03,
                        limits: (0.0, FRAC_PI_2),
                        // Its stay holds it up to about 17° open; past that it drops to flat, as
                        // the engine's hinges have no spring to balance it.
                        friction: mass * 9.81 * fh / 2.0 * 0.3,
                        damping: 2.0,
                        force_n: mass * 9.81 / 2.0 * 0.3 + fit.catch_n,
                        catch_n: fit.catch_n,
                        closes_by_itself: false,
                        reachable: true,
                    });
                    surfaces.push(shelf("behind flap", 0.0, inner_w / 2.0, Some(index)));
                }
            }
            y0 = y1;
        }
        if self.fixed_fronts {
            for part in moving.drain(..) {
                let pose = part.pose(0.0);
                panels.extend(part.panels.into_iter().map(|p| Panel {
                    center: pose.transform_point(p.center),
                    size: (pose.rotation * p.size).abs(),
                    ..p
                }));
            }
            surfaces.retain(|s| s.behind.is_none());
        }
        if self.top_surface {
            surfaces.push(Surface {
                name: "top".into(),
                at: Vec3::new(0.0, h, 0.0),
                half: Vec2::new(w / 2.0 - 0.01, d / 2.0 - 0.01),
                clear_m: 0.6,
                behind: None,
            });
        }
        let travel = moving
            .iter()
            .map(|m| match m.motion {
                Motion::Slide { .. } => m.limits.1,
                Motion::Hinge { axis } if axis.y.abs() > 0.5 => m.panels[0].size.x,
                Motion::Hinge { .. } => m.panels[0].size.y.min(0.6),
            })
            .fold(0.0, f32::max);
        Built {
            panels,
            moving,
            surfaces,
            size: self.size,
            under_m: if self.legs { bottom } else { 0.0 },
            travel_m: travel,
        }
    }
}

/// A table's legs: their side and their centres' distance in from its edges.
pub(crate) const TABLE_LEG_M: f32 = 0.05;
pub(crate) const TABLE_LEG_IN_M: f32 = 0.06;

/// A table: a top on four legs.
pub fn table(size: Vec3, color: Color, stuff: Stuff) -> Built {
    let top_t = 0.03;
    let leg = TABLE_LEG_M;
    let mut panels = vec![Panel::new(
        "top",
        Vec3::new(0.0, size.y - top_t / 2.0, 0.0),
        Vec3::new(size.x, top_t, size.z),
        stuff,
        color,
    )];
    for (sx, sz) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
        let at = Vec3::new(
            sx * (size.x / 2.0 - TABLE_LEG_IN_M),
            (size.y - top_t) / 2.0,
            sz * (size.z / 2.0 - TABLE_LEG_IN_M),
        );
        panels.push(Panel::new(
            "leg",
            at,
            Vec3::new(leg, size.y - top_t, leg),
            stuff,
            color,
        ));
    }
    Built {
        panels,
        moving: Vec::new(),
        surfaces: vec![Surface {
            name: "top".into(),
            at: Vec3::new(0.0, size.y, 0.0),
            half: size.xz() / 2.0 - 0.01,
            clear_m: 0.6,
            behind: None,
        }],
        size,
        under_m: size.y - top_t,
        travel_m: 0.0,
    }
}

/// A bed: frame on legs, slats, mattress and a headboard at its back (−z).
pub fn bed(mattress: Vec2, top_m: f32, head_m: f32, color: Color, cover: Color) -> Built {
    let frame = 0.05;
    let size = Vec3::new(mattress.x + 2.0 * frame, head_m, mattress.y + 2.0 * frame);
    let mattress_h = 0.2;
    let rail_top = top_m - mattress_h + 0.03;
    let legs_h = (rail_top - 0.05).clamp(0.02, 0.15);
    let mut panels = Vec::new();
    for s in [-1.0, 1.0] {
        panels.push(Panel::new(
            "rail",
            Vec3::new(
                s * (size.x / 2.0 - frame / 2.0),
                (rail_top + legs_h) / 2.0,
                0.0,
            ),
            Vec3::new(frame, rail_top - legs_h, size.z),
            Stuff::Oak,
            color,
        ));
        panels.push(Panel::new(
            "rail",
            Vec3::new(
                0.0,
                (rail_top + legs_h) / 2.0,
                s * (size.z / 2.0 - frame / 2.0),
            ),
            Vec3::new(size.x - 2.0 * frame, rail_top - legs_h, frame),
            Stuff::Oak,
            color,
        ));
    }
    for (sx, sz) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
        let at = Vec3::new(
            sx * (size.x / 2.0 - frame / 2.0),
            legs_h / 2.0,
            sz * (size.z / 2.0 - frame / 2.0),
        );
        panels.push(Panel::new(
            "leg",
            at,
            Vec3::new(frame, legs_h, frame),
            Stuff::Oak,
            color,
        ));
    }
    panels.push(Panel::new(
        "slats",
        Vec3::new(0.0, top_m - mattress_h - 0.01, 0.0),
        Vec3::new(mattress.x, 0.02, mattress.y),
        Stuff::Oak,
        color,
    ));
    panels.push(Panel::new(
        "mattress",
        Vec3::new(0.0, top_m - mattress_h / 2.0, 0.0),
        Vec3::new(mattress.x, mattress_h, mattress.y),
        Stuff::Foam,
        cover,
    ));
    panels.push(Panel::new(
        "headboard",
        Vec3::new(0.0, head_m / 2.0, -size.z / 2.0 + 0.02),
        Vec3::new(size.x, head_m, 0.04),
        Stuff::Oak,
        color,
    ));
    Built {
        panels,
        moving: Vec::new(),
        surfaces: vec![Surface {
            name: "bed".into(),
            at: Vec3::new(0.0, top_m, 0.04),
            half: mattress / 2.0 - Vec2::new(0.05, 0.08),
            clear_m: 1.0,
            behind: None,
        }],
        size,
        under_m: legs_h,
        travel_m: 0.0,
    }
}

/// A flat screen on a foot, its back to −z.
pub fn screen(width: f32, height: f32, foot: f32) -> Built {
    let black = Color::srgb(0.02, 0.02, 0.025);
    let panels = vec![
        Panel::new(
            "screen",
            Vec3::new(0.0, foot + height / 2.0, 0.0),
            Vec3::new(width, height, 0.04),
            Stuff::Plastic,
            black,
        ),
        Panel::new(
            "neck",
            Vec3::new(0.0, foot / 2.0 + 0.01, -0.03),
            Vec3::new(0.06, foot, 0.03),
            Stuff::Steel,
            black,
        ),
        Panel::new(
            "foot",
            Vec3::new(0.0, 0.01, -0.02),
            Vec3::new((width * 0.4).min(0.4), 0.02, 0.2),
            Stuff::Steel,
            black,
        ),
    ];
    Built {
        panels,
        moving: Vec::new(),
        surfaces: Vec::new(),
        size: Vec3::new(width, foot + height, 0.22),
        under_m: 0.0,
        travel_m: 0.0,
    }
}

/// An open box: a basket, bin or toy box. With a lid hinged at its back if `lid`.
pub fn tub(size: Vec3, stuff: Stuff, color: Color, lid: bool) -> Built {
    let t = if stuff == Stuff::Plastic {
        0.004
    } else {
        BOARD_M
    };
    let mut panels = vec![Panel::new(
        "bottom",
        Vec3::new(0.0, t / 2.0, 0.0),
        Vec3::new(size.x, t, size.z),
        stuff,
        color,
    )];
    let wall_h = size.y - if lid { BOARD_M } else { 0.0 };
    for s in [-1.0, 1.0] {
        panels.push(Panel::new(
            "wall",
            Vec3::new(s * (size.x / 2.0 - t / 2.0), wall_h / 2.0, 0.0),
            Vec3::new(t, wall_h, size.z - 2.0 * t),
            stuff,
            color,
        ));
        panels.push(Panel::new(
            "wall",
            Vec3::new(0.0, wall_h / 2.0, s * (size.z / 2.0 - t / 2.0)),
            Vec3::new(size.x, wall_h, t),
            stuff,
            color,
        ));
    }
    let mut moving = Vec::new();
    if lid {
        // A light framed lid, so that a lid support that holds it can still be lifted with 10-20 N.
        let lid_panel = Panel::new(
            "lid",
            Vec3::new(0.0, BOARD_M / 2.0, size.z / 2.0),
            Vec3::new(size.x, BOARD_M, size.z),
            Stuff::HollowCore,
            color,
        );
        let mass = lid_panel.mass_kg();
        // The lid support (ASTM F834) holds it at any angle: its friction outweighs the lid.
        let holding = mass * 9.81 * size.z / 2.0 * 1.1;
        moving.push(Moving {
            name: "lid".into(),
            motion: Motion::Hinge { axis: Vec3::NEG_X },
            origin: Vec3::new(0.0, wall_h, -size.z / 2.0),
            panels: vec![lid_panel],
            handle: Vec3::new(0.0, BOARD_M, size.z),
            // Short of upright, so that open it doesn't lean on the wall behind and rattle there.
            limits: (0.0, 85f32.to_radians()),
            friction: holding,
            damping: 0.5,
            force_n: 2.0 * holding / size.z,
            catch_n: 0.0,
            closes_by_itself: false,
            reachable: true,
        });
    }
    Built {
        panels,
        moving,
        surfaces: vec![Surface {
            name: "inside".into(),
            at: Vec3::new(0.0, t, 0.0),
            half: size.xz() / 2.0 - t - 0.01,
            clear_m: wall_h - t,
            behind: lid.then_some(0),
        }],
        size,
        under_m: 0.0,
        travel_m: 0.0,
    }
}

/// Sides and a seat: a bench.
pub fn bench(size: Vec3, color: Color) -> Built {
    let t = 0.03;
    let mut panels = vec![Panel::new(
        "seat",
        Vec3::new(0.0, size.y - t / 2.0, 0.0),
        Vec3::new(size.x, t, size.z),
        Stuff::Oak,
        color,
    )];
    for s in [-1.0, 1.0] {
        panels.push(Panel::new(
            "side",
            Vec3::new(s * (size.x / 2.0 - t / 2.0), (size.y - t) / 2.0, 0.0),
            Vec3::new(t, size.y - t, size.z),
            Stuff::Oak,
            color,
        ));
    }
    panels.push(Panel::new(
        "shelf",
        Vec3::new(0.0, 0.1, 0.0),
        Vec3::new(size.x - 2.0 * t, 0.02, size.z),
        Stuff::Oak,
        color,
    ));
    Built {
        panels,
        moving: Vec::new(),
        surfaces: vec![
            Surface {
                name: "seat".into(),
                at: Vec3::new(0.0, size.y, 0.0),
                half: size.xz() / 2.0 - 0.02,
                clear_m: 0.5,
                behind: None,
            },
            Surface {
                name: "shoe shelf".into(),
                at: Vec3::new(0.0, 0.11, 0.0),
                half: Vec2::new(size.x / 2.0 - t - 0.01, size.z / 2.0 - 0.01),
                clear_m: size.y - 0.15,
                behind: None,
            },
        ],
        size,
        under_m: 0.0,
        travel_m: 0.0,
    }
}

/// A room door's leaf with its handle, hinged at its origin, reaching along +x when closed.
pub fn leaf(width: f32, height: f32, thickness: f32, handle_m: f32, color: Color) -> Vec<Panel> {
    vec![
        Panel::new(
            "leaf",
            Vec3::new(width / 2.0, height / 2.0, 0.0),
            Vec3::new(width - 0.004, height - 0.01, thickness),
            Stuff::HollowCore,
            color,
        ),
        Panel::new(
            "handle",
            Vec3::new(width - 0.065, handle_m, thickness / 2.0 + 0.03),
            Vec3::new(0.12, 0.02, 0.02),
            Stuff::Steel,
            HANDLE,
        ),
        Panel::new(
            "handle",
            Vec3::new(width - 0.065, handle_m, -thickness / 2.0 - 0.03),
            Vec3::new(0.12, 0.02, 0.02),
            Stuff::Steel,
            HANDLE,
        ),
        Panel::new(
            "spindle",
            Vec3::new(width - 0.065, handle_m, 0.0),
            Vec3::new(0.012, 0.012, thickness + 0.04),
            Stuff::Steel,
            HANDLE,
        ),
    ]
}

/// An office chair: a five-star foot, a column, seat and back, all one body that rolls.
pub fn office_chair(color: Color) -> Built {
    let black = Color::srgb(0.05, 0.05, 0.05);
    let mut panels = Vec::new();
    // Four spokes stand in for the five of a real foot.
    panels.push(Panel::new(
        "foot",
        Vec3::Y * 0.045,
        Vec3::new(0.6, 0.03, 0.05),
        Stuff::Plastic,
        black,
    ));
    panels.push(Panel::new(
        "foot",
        Vec3::Y * 0.045,
        Vec3::new(0.05, 0.03, 0.6),
        Stuff::Plastic,
        black,
    ));
    for dir in [Vec3::X, Vec3::NEG_X, Vec3::Z, Vec3::NEG_Z] {
        panels.push(Panel::new(
            "castor",
            dir * 0.3 + Vec3::Y * 0.015,
            Vec3::splat(0.03),
            Stuff::Rubber,
            black,
        ));
    }
    panels.push(Panel::new(
        "column",
        Vec3::Y * 0.25,
        Vec3::new(0.05, 0.36, 0.05),
        Stuff::Steel,
        black,
    ));
    panels.push(Panel::new(
        "seat",
        Vec3::Y * 0.47,
        Vec3::new(0.48, 0.08, 0.46),
        Stuff::Foam,
        color,
    ));
    panels.push(Panel::new(
        "back",
        Vec3::new(0.0, 0.78, -0.22),
        Vec3::new(0.44, 0.5, 0.06),
        Stuff::Foam,
        color,
    ));
    Built {
        panels,
        moving: Vec::new(),
        surfaces: vec![Surface {
            name: "seat".into(),
            at: Vec3::Y * 0.51,
            half: Vec2::splat(0.2),
            clear_m: 0.4,
            behind: None,
        }],
        size: Vec3::new(0.64, 1.03, 0.64),
        under_m: 0.0,
        travel_m: 0.0,
    }
}

/// A lamp on a round foot: a pole and a shade.
pub fn floor_lamp(height: f32, color: Color) -> Built {
    let metal = Color::srgb(0.15, 0.15, 0.15);
    Built {
        panels: vec![
            Panel::new(
                "foot",
                Vec3::Y * 0.01,
                Vec3::new(0.3, 0.02, 0.3),
                Stuff::Steel,
                metal,
            ),
            Panel::new(
                "pole",
                Vec3::Y * height / 2.0,
                Vec3::new(0.025, height, 0.025),
                Stuff::Steel,
                metal,
            ),
            Panel::new(
                "shade",
                Vec3::Y * (height - 0.12),
                Vec3::new(0.36, 0.24, 0.36),
                Stuff::Plastic,
                color,
            ),
        ],
        moving: Vec::new(),
        surfaces: Vec::new(),
        size: Vec3::new(0.36, height, 0.36),
        under_m: 0.0,
        travel_m: 0.0,
    }
}

/// A rail with hooks on a wall, its back at −z.
pub fn coat_rail(width: f32, height: f32) -> Built {
    let wood = Color::srgb(0.6, 0.45, 0.3);
    let mut panels = vec![Panel::new(
        "rail",
        Vec3::new(0.0, height, -0.04),
        Vec3::new(width, 0.1, 0.02),
        Stuff::Oak,
        wood,
    )];
    let hooks = (width / 0.15) as usize;
    for i in 0..hooks {
        let x = -width / 2.0 + (i as f32 + 0.5) * width / hooks as f32;
        panels.push(Panel::new(
            "hook",
            Vec3::new(x, height, -0.005),
            Vec3::new(0.015, 0.015, 0.05),
            Stuff::Steel,
            HANDLE,
        ));
    }
    Built {
        panels,
        moving: Vec::new(),
        surfaces: Vec::new(),
        size: Vec3::new(width, height + 0.05, 0.1),
        under_m: height - 0.05,
        travel_m: 0.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drawers_and_doors_open_to_their_stops() {
        let cabinet = Cabinet {
            size: Vec3::new(0.6, 0.8, 0.5),
            plinth_m: 0.1,
            legs: false,
            rows: vec![
                (Row::Flap, 0.3),
                (Row::Doors(2), 0.4),
                (Row::Drawers(1), 0.3),
            ],
            color: Color::WHITE,
            front_color: Color::WHITE,
            fittings: Fittings::default(),
            fixed_fronts: false,
            top_surface: true,
            back: true,
        }
        .build();
        let run = |pose: Transform| {
            let mut app = headless_app(0);
            let tree = app
                .world_mut()
                .spawn(BodyTree(cabinet.body("cabinet", pose, false, &[])))
                .id();
            app.finish();
            app.cleanup();
            for _ in 0..240 {
                app.update();
            }
            let physics = app.world().resource::<Physics>();
            cabinet
                .moving
                .iter()
                .map(|m| match m.motion {
                    Motion::Hinge { .. } => physics.hinge(tree, &m.name).unwrap().0 - m.limits.1,
                    Motion::Slide { .. } => physics.slide(tree, &m.name).unwrap().0 - m.limits.1,
                })
                .collect::<Vec<_>>()
        };
        let upright = run(Transform::IDENTITY);
        for (shut, part) in upright.iter().zip(&cabinet.moving) {
            assert!(
                (shut + part.limits.1).abs() < 0.01,
                "shut when left alone: {upright:?}"
            );
        }
        // Tipped forward, they fall open until their stops hold them. Doors hang at 90°, short
        // of their 110°.
        let tipped = Transform::from_xyz(0.0, 1.5, 0.0).with_rotation(Quat::from_rotation_x(1.05));
        let opened = run(tipped);
        for (left, part) in opened.iter().zip(&cabinet.moving) {
            let door = part.name.starts_with("door");
            let wanted = if door { -0.45..0.0 } else { -0.02..0.02 };
            assert!(
                wanted.contains(left),
                "{} is {left} from its stop",
                part.name
            );
        }
    }

    #[test]
    fn a_free_cabinet_on_a_plinth_stands_level_and_rests() {
        let cabinet = Cabinet {
            size: Vec3::new(1.2, 0.45, 0.45),
            plinth_m: 0.05,
            legs: false,
            rows: vec![(Row::Drawers(2), 1.0)],
            color: Color::WHITE,
            front_color: Color::WHITE,
            fittings: Fittings::default(),
            fixed_fronts: false,
            top_surface: true,
            back: true,
        }
        .build();
        let mut app = headless_app(0);
        let floor = GeomDef::new(
            "floor",
            Shape::Box(Vec3::new(4.0, 0.1, 4.0)),
            0.0,
            Stuff::Oak.spec(),
        );
        app.world_mut()
            .spawn((StaticGeom(floor), Transform::from_xyz(0.0, -0.05, 0.0)));
        let pose = Transform::from_xyz(0.0, 0.001, 0.0);
        let tree = app
            .world_mut()
            .spawn(BodyTree(cabinet.body("cabinet", pose, true, &[])))
            .id();
        app.finish();
        app.cleanup();
        for _ in 0..120 {
            app.update();
        }
        let turned = app.world().get::<Transform>(tree).unwrap().rotation;
        assert!(turned.angle_between(Quat::IDENTITY) < 0.01, "{turned}");
        assert!(app.world().resource::<Physics>().asleep(tree));
    }
}
