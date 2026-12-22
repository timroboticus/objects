//! Where the robot can go: floor kept free, places reached from a door, and paths.

use super::*;

/// Floor that furniture must leave free.
#[derive(Clone, Debug)]
pub(super) enum Keep {
    Rect(Rect),
    Sweep(Sweep),
    /// Free up to this height: a piece on legs may stand over it.
    Below(Rect, f32),
}

impl Keep {
    pub(super) fn meets(&self, rect: &Rect) -> bool {
        match self {
            Keep::Rect(r) | Keep::Below(r, _) => r.meets(rect, 0.0),
            Keep::Sweep(s) => s.meets(rect),
        }
    }
}

/// Where the robot can stand, reached from a door.
pub struct Reached {
    pub points: Vec<Vec2>,
    low: Vec2,
    size: IVec2,
    seen: Vec<bool>,
}

impl Reached {
    /// Places 0.05 m apart that a robot reaches from `from` through places where `free` holds.
    pub fn new(interior: &Interior, from: &[Vec2], free: impl Fn(Vec2) -> bool) -> Self {
        let cell_m = 0.05;
        let size_m = interior.floor.size;
        let low = -size_m / 2.0;
        let size = (size_m / cell_m).ceil().as_ivec2() + 1;
        let point = |c: IVec2| low + c.as_vec2() * cell_m;
        let n = (size.x * size.y) as usize;
        let mut seen = vec![false; n];
        let mut points = Vec::new();
        let mut todo = VecDeque::new();
        for start in from {
            todo.push_back(((*start - low) / cell_m).round().as_ivec2());
        }
        while let Some(c) = todo.pop_front() {
            if c.x < 0 || c.y < 0 || c.x >= size.x || c.y >= size.y {
                continue;
            }
            let i = (c.y * size.x + c.x) as usize;
            if std::mem::replace(&mut seen[i], true) || !free(point(c)) {
                continue;
            }
            points.push(point(c));
            for d in [IVec2::X, IVec2::NEG_X, IVec2::Y, IVec2::NEG_Y] {
                todo.push_back(c + d);
            }
        }
        let mut reached = vec![false; n];
        for p in &points {
            let c = ((*p - low) / cell_m).round().as_ivec2();
            reached[(c.y * size.x + c.x) as usize] = true;
        }
        Self {
            points,
            low,
            size,
            seen: reached,
        }
    }

    /// Whether every place reached here is reached in `other` too, except those for which
    /// `except` holds.
    pub(super) fn kept_in(&self, other: &Reached, except: impl Fn(Vec2) -> bool) -> bool {
        self.points.iter().all(|&p| {
            let c = ((p - other.low) / 0.05).round().as_ivec2();
            let inside = c.x >= 0 && c.y >= 0 && c.x < other.size.x && c.y < other.size.y;
            except(p) || (inside && other.seen[(c.y * other.size.x + c.x) as usize])
        })
    }

    /// Whether a reached place is within `distance` of what `far` measures.
    pub fn near(&self, distance: f32, far: impl Fn(Vec2) -> f32) -> bool {
        self.points.iter().any(|&p| far(p) <= distance)
    }
}

/// Points just inside the room in front of a door, from where the robot comes in.
pub fn door_steps(room: &Interior, door: &Door, radius: f32) -> Vec<Vec2> {
    let wall = &room.walls[door.wall];
    let middle = door.middle(&room.walls);
    (0..16)
        .map(|i| middle + wall.inward() * (radius + 0.02 + i as f32 * 0.05))
        .collect()
}

impl Maker<'_> {
    /// Whether a thing `height` high may lie on the floor there (M1, M4).
    pub(super) fn floor_ok(&self, rect: &Rect, height: f32) -> bool {
        let walls = &self.room.walls;
        // The inner corner of an L can reach into a rectangle whose corners are all on the floor.
        let on_floor = rect
            .corners()
            .iter()
            .all(|&p| self.room.floor.holds(p, 0.0))
            && self.room.floor.corners().iter().all(|&c| !rect.contains(c));
        let points: Vec<Vec2> = rect.corners().into_iter().chain([rect.at]).collect();
        let doors = self.room.doors.iter().all(|d| {
            let frame = Wall {
                from: walls[d.wall].at(d.along_m - d.width_m / 2.0),
                to: walls[d.wall].at(d.along_m + d.width_m / 2.0),
            };
            points.iter().all(|&p| frame.distance(p) >= 0.6)
                && !d.front(walls).meets(rect, -0.003)
                && d.sweep(walls).is_none_or(|s| !s.meets(rect))
        });
        let furniture = self.room.furniture.iter().all(|f| {
            let under = f.under_m > height + 0.03 && f.feet().iter().all(|l| !l.meets(rect, 0.005));
            f.is_mat() || f.base_m >= 0.5 || under || !f.rect.meets(rect, 0.005)
        });
        let radiators = self
            .room
            .radiators
            .iter()
            .all(|(r, _, _)| !r.meets(rect, 0.01));
        let fronts = self
            .room
            .opened_fronts()
            .iter()
            .all(|r| !r.meets(rect, 0.01));
        let kept = self.room.wall_space.is_none_or(|w| !w.meets(rect, 0.01));
        on_floor && doors && furniture && radiators && fronts && kept
    }

    /// How far the floor goes on behind a piece.
    pub(super) fn behind(&self, rect: &Rect) -> f32 {
        let back = rect.world(Vec2::new(0.0, -rect.half.y));
        let out = turn(rect.yaw, Vec2::NEG_Y);
        (1..=150)
            .map(|k| k as f32 * 0.01)
            .find(|&d| !self.room.floor.holds(back + out * d, 0.0))
            .unwrap_or(1.5)
    }

    /// Whether a path as wide as a person leads from the first door to every other door and
    /// near every front that opens, and the robot to the front itself (rule P1).
    pub(super) fn paths_ok(&self) -> bool {
        let room = &self.room;
        let r = self.config.robot_radius_m;
        let width = 0.8f32.max(2.0 * r + 0.2);
        let steps = door_steps(room, &room.doors[0], width / 2.0);
        let path = Reached::new(room, &steps, |p| {
            room.floor.holds(p, width / 2.0) && room.clear_of_furniture(p, width / 2.0)
        });
        let steps = door_steps(room, &room.doors[0], r);
        let robot = Reached::new(room, &steps, |p| {
            room.floor.holds(p, r) && room.clear_of_furniture(p, r)
        });
        let fronts = room.furniture.iter().filter(|f| {
            !f.is_mat()
                && f.base_m == 0.0
                && !f.loose
                && f.built().is_some_and(|b| !b.moving.is_empty())
        });
        let reach = self.config.reach_m;
        fronts.map(|f| f.rect.front(0.02)).all(|front| {
            path.near(width / 2.0 + 0.6, |p| front.distance(p))
                && robot.near(r + reach, |p| front.distance(p))
        }) && room.doors.iter().skip(1).all(|door| {
            door_steps(room, door, r)
                .iter()
                .any(|s| path.near(width / 2.0 + 0.3, |p| p.distance(*s)))
        })
    }

    /// Places the robot reaches past what lies on the floor.
    pub(super) fn reach_now(&self) -> Reached {
        let radius = self.config.robot_radius_m;
        let steps = door_steps(&self.room, &self.room.doors[0], radius);
        Reached::new(&self.room, &steps, |p| self.room.is_free(p, radius))
    }

    /// Whether a thing on the floor leaves the robot every place it had, but those beside the
    /// thing itself, and keeps fronts that open free (rule P2). If so, the robot's reach is
    /// updated with it there.
    pub(super) fn leaves_way(&mut self, thing: Thing) -> bool {
        let radius = self.config.robot_radius_m;
        let fronts = self.keep.iter().any(|(k, o)| {
            o.is_some_and(|o| {
                self.room.furniture[o]
                    .built()
                    .is_some_and(|b| !b.moving.is_empty())
            }) && k.meets(&thing.rect)
        });
        if fronts {
            return false;
        }
        let before = self.reach_now();
        self.room.things.push(thing);
        let after = self.reach_now();
        let rect = self.room.things.last().expect("pushed").rect;
        let reach = radius + self.config.reach_m;
        let targets: Vec<Rect> = self
            .room
            .things
            .iter()
            .map(|t| t.rect)
            .chain(
                self.room
                    .homes
                    .iter()
                    .map(|h| Rect::new(h.at.xz(), h.yaw, h.half)),
            )
            .collect();
        let kept = before.kept_in(&after, |p| rect.distance(p) <= radius + 0.08)
            && targets.iter().all(|t| {
                !before.near(reach, |p| t.distance(p)) || after.near(reach, |p| t.distance(p))
            });
        self.room.things.pop();
        if kept {
            self.reached = Some(after);
        }
        kept
    }

    /// Whether the robot can get within reach of it.
    pub(super) fn reachable(&self, rect: &Rect) -> bool {
        let reach = self.config.robot_radius_m + self.config.reach_m;
        self.reached
            .as_ref()
            .is_some_and(|r| r.near(reach, |p| rect.distance(p)))
    }
}
