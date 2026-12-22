//! Whether a piece fits where it would stand, and adding it.

use super::*;

impl Maker<'_> {
    /// Whether a piece may stand there: on the floor, clear of furniture (except `allowed`), of
    /// what must stay free, and of windows if it is high.
    pub(super) fn fits(
        &self,
        rect: &Rect,
        height: f32,
        base: f32,
        allowed: &[usize],
        mat: bool,
    ) -> bool {
        self.fits_legged(rect, height, base, allowed, mat, 0.0)
    }

    pub(super) fn fits_legged(
        &self,
        rect: &Rect,
        height: f32,
        base: f32,
        allowed: &[usize],
        mat: bool,
        under: f32,
    ) -> bool {
        let legged = under >= 0.08;
        let floor = &self.room.floor;
        let inside = rect.samples(0.1).iter().all(|&p| floor.holds(p, 0.0));
        if !inside {
            return false;
        }
        let walls = &self.room.walls;
        if mat {
            let mats = self.room.furniture.iter().enumerate();
            let mut others = mats.filter(|(i, f)| !allowed.contains(i) && f.is_mat());
            let sweeps = self.room.doors.iter().filter_map(|d| d.sweep(walls));
            // A door's leaf clears a rug of up to 10 mm (D2).
            let thin = height <= 0.010 + 1e-6;
            return !others.any(|(_, f)| f.rect.meets(rect, 0.0))
                && (thin || sweeps.clone().all(|s| !s.meets(rect)));
        }
        let robot = 2.0 * self.config.robot_radius_m + 0.05;
        // Either touching or with room for the robot between (P5), unless one stands on legs
        // that a vacuum gets under.
        let spaced = |other: &Furniture| {
            let pocket = !legged && other.under_m < 0.08 && !other.loose;
            !other.rect.meets(rect, -0.001)
                && (!pocket || other.rect.meets(rect, 0.03) || !other.rect.meets(rect, robot))
        };
        let high = base >= 1.0;
        for (i, f) in self.room.furniture.iter().enumerate() {
            let apart = f.base_m >= base + height || base >= f.base_m + f.height_m;
            if allowed.contains(&i) || f.is_mat() || apart {
                continue;
            }
            if !spaced(f) {
                return false;
            }
        }
        if !high {
            let kept = self.keep.iter().filter(|(k, o)| {
                o.is_none_or(|o| !allowed.contains(&o))
                    && !matches!(k, Keep::Below(_, h) if under >= *h)
            });
            if kept.clone().any(|(k, _)| k.meets(rect)) {
                return false;
            }
            if self
                .room
                .radiators
                .iter()
                .any(|(r, _, top)| under < top + 0.05 && r.meets(rect, 0.0))
            {
                return false;
            }
        }
        self.room.windows.iter().all(|w| {
            height <= w.sill_m - 0.05 || base >= w.head_m || !w.front(walls).meets(rect, 0.0)
        })
    }

    /// Free floor in front of a piece, where it opens, that nothing else may take (C5).
    pub(super) fn front_depth(&self, index: usize, extra: f32) -> f32 {
        let f = &self.room.furniture[index];
        let r = self.config.robot_radius_m;
        match f.built() {
            Some(b) if !b.moving.is_empty() => (b.travel_m + 2.0 * r + 0.1).max(extra),
            _ => extra,
        }
    }

    /// Where the doors of a piece swing, wide open (rule D7).
    pub(super) fn swings(&self, index: usize) -> Vec<Rect> {
        let f = &self.room.furniture[index];
        f.built().map_or(Vec::new(), |b| {
            b.moving
                .iter()
                .filter(|m| matches!(m.motion, Motion::Hinge { axis } if axis.y.abs() > 0.5))
                .filter_map(|m| m.footprint(m.limits.1, &f.rect))
                .collect()
        })
    }

    pub(super) fn front_fits(&self, index: usize, depth: f32) -> bool {
        let f = &self.room.furniture[index];
        let front = f.rect.front(depth);
        let inside = front
            .samples(0.1)
            .iter()
            .all(|&p| self.room.floor.holds(p, 0.0));
        let clear = self.room.furniture.iter().enumerate().all(|(i, o)| {
            i == index
                || o.is_mat()
                || o.loose
                || o.base_m >= 1.0
                || self.group[i] == Some(index)
                || o.under_m >= f.height_m
                || !o.rect.meets(&front, -0.001)
        });
        inside && clear
    }

    pub(super) fn add(
        &mut self,
        mut furniture: Furniture,
        group: Option<usize>,
        item: Option<usize>,
    ) -> usize {
        furniture.partner = furniture.partner.or(group);
        self.room.furniture.push(furniture);
        self.group.push(group);
        self.items.push(item);
        self.room.furniture.len() - 1
    }

    pub(super) fn remove_last(&mut self) {
        self.room.furniture.pop();
        self.group.pop();
        self.items.pop();
    }

    pub(super) fn named(&self, name: &str) -> Vec<usize> {
        (0..self.room.furniture.len())
            .filter(|&i| self.room.furniture[i].name == name)
            .collect()
    }

    /// A piece with its back to a wall, `along` it, with a gap behind.
    pub(super) fn on_wall(&self, w: usize, along: f32, size: Vec2, gap: f32) -> Rect {
        let wall = self.room.walls[w];
        let at = wall.at(along) + wall.inward() * (size.y / 2.0 + gap);
        Rect::new(at, yaw_of(wall.inward()), size / 2.0)
    }
}
