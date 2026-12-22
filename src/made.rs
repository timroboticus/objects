//! Things that neither source has, made here from boxes and prisms in their real size.

use std::f32::consts::TAU;
use std::sync::Arc;

use bevy::prelude::*;
use engine::prelude::*;

use crate::load::{Object, Place, Spec, Top};

/// Boxes and prisms of one colour each, standing on y = 0. Each is a convex piece.
#[derive(Default)]
struct Shapes {
    vertices: Vec<Vertex>,
    triangles: Vec<Triangle>,
    surfaces: Vec<Surface>,
    hulls: Vec<Vec<Vec3>>,
}

impl Shapes {
    fn surface(&mut self, color: Color) -> u32 {
        self.surfaces.push(Surface {
            color,
            texture: None,
            roughness: Some(0.8),
        });
        self.surfaces.len() as u32 - 1
    }

    /// A convex piece from a ring of corners at the bottom and one at the top.
    fn prism(&mut self, bottom: &[Vec3], top: &[Vec3], color: Color) {
        let surface = self.surface(color);
        let n = bottom.len();
        let mut face = |corners: &[Vec3]| {
            let normal = (corners[1] - corners[0])
                .cross(corners[2] - corners[0])
                .normalize_or_zero();
            let first = self.vertices.len() as u32;
            self.vertices.extend(corners.iter().map(|&position| Vertex {
                position,
                normal,
                uv: Vec2::ZERO,
            }));
            for i in 1..corners.len() as u32 - 1 {
                self.triangles.push(Triangle {
                    vertices: [first, first + i, first + i + 1],
                    surface,
                });
            }
        };
        let down: Vec<Vec3> = bottom.iter().rev().copied().collect();
        face(&down);
        face(top);
        for i in 0..n {
            let j = (i + 1) % n;
            face(&[bottom[i], bottom[j], top[j], top[i]]);
        }
        self.hulls.push(bottom.iter().chain(top).copied().collect());
    }

    fn cuboid(&mut self, center: Vec3, size: Vec3, color: Color) {
        let h = size / 2.0;
        let ring = |y: f32| {
            [(-1.0, -1.0), (-1.0, 1.0), (1.0, 1.0), (1.0, -1.0)]
                .map(|(x, z)| center + Vec3::new(x * h.x, y, z * h.z))
        };
        self.prism(&ring(-h.y), &ring(h.y), color);
    }

    /// Upright, with `sides` corners.
    fn cylinder(&mut self, center: Vec3, radius: f32, height: f32, sides: usize, color: Color) {
        let ring = |y: f32| -> Vec<Vec3> {
            (0..sides)
                .map(|i| {
                    let a = -(i as f32) * TAU / sides as f32;
                    center + Vec3::new(radius * a.cos(), y, radius * a.sin())
                })
                .collect()
        };
        self.prism(&ring(-height / 2.0), &ring(height / 2.0), color);
    }

    fn object(self, id: &str, class: &str, mass_kg: f32) -> Object {
        let corners = self
            .triangles
            .iter()
            .map(|t| t.vertices.map(|v| self.vertices[v as usize].position));
        let top = Top::of(corners.collect::<Vec<_>>().into_iter());
        let balance = crate::load::Balance::of(&self.hulls);
        let mesh = MeshAsset::new(self.vertices, self.triangles, self.surfaces, self.hulls)
            .expect("made of closed prisms");
        Object {
            spec: Spec {
                id: id.into(),
                class: class.into(),
                mass_kg,
                place: Place::Thing,
                friction: None,
                source: "made by the objects module".into(),
                credit: "objects module".into(),
                license: "MIT OR Apache-2.0".into(),
            },
            mesh: Arc::new(mesh),
            top: Arc::new(top),
            balance: Arc::new(balance),
        }
    }
}

fn srgb(r: u8, g: u8, b: u8) -> Color {
    Color::srgb_u8(r, g, b)
}

pub(crate) fn one_box(id: &str, class: &str, kg: f32, size: Vec3, color: Color) -> Object {
    let mut s = Shapes::default();
    s.cuboid(Vec3::Y * size.y / 2.0, size, color);
    s.object(id, class, kg)
}

/// Everything made here. Sizes are W × H × D, masses estimates.
pub fn things() -> Vec<Object> {
    let mut all = vec![
        one_box(
            "remote",
            "remote",
            0.15,
            Vec3::new(0.045, 0.02, 0.17),
            srgb(25, 25, 28),
        ),
        one_box(
            "phone",
            "cell phone",
            0.18,
            Vec3::new(0.075, 0.008, 0.15),
            srgb(15, 15, 20),
        ),
        one_box(
            "keys",
            "keys",
            0.05,
            Vec3::new(0.07, 0.012, 0.03),
            srgb(170, 165, 150),
        ),
        one_box(
            "mail",
            "mail",
            0.02,
            Vec3::new(0.11, 0.003, 0.22),
            srgb(235, 230, 215),
        ),
        one_box(
            "papers",
            "paper",
            0.03,
            Vec3::new(0.21, 0.004, 0.297),
            srgb(245, 245, 240),
        ),
        one_box(
            "magazine",
            "book",
            0.25,
            Vec3::new(0.21, 0.006, 0.28),
            srgb(190, 60, 60),
        ),
        one_box(
            "grocery_bag",
            "bag",
            1.5,
            Vec3::new(0.30, 0.35, 0.17),
            srgb(175, 140, 95),
        ),
    ];
    let books = [
        (
            "book_red",
            Vec3::new(0.15, 0.03, 0.22),
            srgb(150, 40, 35),
            0.45,
        ),
        (
            "book_blue",
            Vec3::new(0.13, 0.02, 0.20),
            srgb(40, 70, 140),
            0.30,
        ),
        (
            "book_green",
            Vec3::new(0.17, 0.04, 0.24),
            srgb(50, 110, 70),
            0.65,
        ),
        (
            "book_yellow",
            Vec3::new(0.20, 0.015, 0.26),
            srgb(220, 180, 50),
            0.40,
        ),
    ];
    for (id, size, color, kg) in books {
        all.push(one_box(id, "book", kg, size, color));
    }
    let blocks = [
        ("block_red", srgb(200, 40, 40)),
        ("block_blue", srgb(40, 80, 200)),
        ("block_yellow", srgb(230, 200, 40)),
    ];
    for (id, color) in blocks {
        all.push(one_box(id, "block", 0.04, Vec3::splat(0.04), color));
    }
    let cushions = [
        ("cushion_grey", srgb(120, 120, 125)),
        ("cushion_mustard", srgb(200, 150, 40)),
        ("cushion_teal", srgb(40, 120, 120)),
    ];
    for (id, color) in cushions {
        let mut s = Shapes::default();
        s.cuboid(Vec3::Y * 0.075, Vec3::new(0.43, 0.15, 0.43), color);
        all.push(s.object(id, "cushion", 0.4));
    }

    let mut fork = Shapes::default();
    let steel = srgb(190, 190, 195);
    fork.cuboid(
        Vec3::new(0.0, 0.004, -0.035),
        Vec3::new(0.012, 0.008, 0.12),
        steel,
    );
    fork.cuboid(
        Vec3::new(0.0, 0.006, 0.06),
        Vec3::new(0.025, 0.004, 0.07),
        steel,
    );
    all.push(fork.object("fork", "fork", 0.04));

    let mut tumbler = Shapes::default();
    tumbler.cylinder(Vec3::Y * 0.06, 0.037, 0.12, 12, srgb(90, 160, 200));
    all.push(tumbler.object("tumbler", "cup", 0.12));

    let mut pen = Shapes::default();
    pen.cuboid(
        Vec3::Y * 0.005,
        Vec3::new(0.01, 0.01, 0.14),
        srgb(30, 50, 160),
    );
    all.push(pen.object("pen", "pen", 0.01));

    let mut ball = Shapes::default();
    let white = srgb(240, 240, 235);
    ball.cylinder(Vec3::Y * 0.025, 0.03, 0.05, 8, white);
    all.push(ball.object("paper_ball", "paper ball", 0.005));

    let mut umbrella = Shapes::default();
    umbrella.cylinder(Vec3::Y * 0.42, 0.03, 0.84, 8, srgb(20, 30, 60));
    umbrella.cylinder(Vec3::Y * 0.87, 0.012, 0.06, 6, srgb(60, 40, 25));
    all.push(umbrella.object("umbrella", "umbrella", 0.4));

    let mut handbag = Shapes::default();
    let leather = srgb(110, 60, 35);
    handbag.cuboid(Vec3::Y * 0.11, Vec3::new(0.30, 0.22, 0.12), leather);
    handbag.cuboid(
        Vec3::new(-0.09, 0.25, 0.0),
        Vec3::new(0.02, 0.06, 0.015),
        leather,
    );
    handbag.cuboid(
        Vec3::new(0.09, 0.25, 0.0),
        Vec3::new(0.02, 0.06, 0.015),
        leather,
    );
    handbag.cuboid(
        Vec3::new(0.0, 0.285, 0.0),
        Vec3::new(0.2, 0.015, 0.015),
        leather,
    );
    all.push(handbag.object("handbag", "handbag", 0.6));

    let mut tray = Shapes::default();
    let birch = srgb(200, 170, 120);
    tray.cuboid(Vec3::Y * 0.004, Vec3::new(0.46, 0.008, 0.34), birch);
    for (center, size) in [
        (Vec3::new(0.0, 0.025, 0.165), Vec3::new(0.46, 0.05, 0.01)),
        (Vec3::new(0.0, 0.025, -0.165), Vec3::new(0.46, 0.05, 0.01)),
        (Vec3::new(0.225, 0.025, 0.0), Vec3::new(0.01, 0.05, 0.32)),
        (Vec3::new(-0.225, 0.025, 0.0), Vec3::new(0.01, 0.05, 0.32)),
    ] {
        tray.cuboid(center, size, birch);
    }
    all.push(tray.object("tray", "tray", 0.8));
    all
}
