//! What is in a room made from a recipe, as a person giving the robot tasks sees it.

use bevy::prelude::*;

use crate::interior::{Interior, Look, Support};
use crate::load::Objects;
use crate::room::RoomLayout;

/// A piece of furniture, a thing or a garment.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    /// `f3`, `t12` or `g0`: furniture, thing or garment and its index in the [`Interior`].
    pub id: String,
    /// Its class, such as `couch`, `cup` or `sock`.
    pub class: String,
    /// On the floor plan (x, z), and the height of its bottom.
    pub at: Vec2,
    pub height_m: f32,
    /// The id of the piece that it is on or in, `None` on the floor or a rug.
    pub on: Option<String>,
    /// The class of the furniture where it belongs; `None` for furniture.
    pub belongs: Option<String>,
    /// Out of place.
    pub mess: bool,
    /// `None` if it can't be opened, else whether it is open.
    pub open: Option<bool>,
}

/// Dirt of one zone of a room, such as the floor around the table.
#[derive(Clone, Debug, PartialEq)]
pub struct Patch {
    pub id: String,
    pub name: String,
    pub at: Vec2,
    pub radius_m: f32,
    /// What the specks stand for, kg.
    pub kg: f32,
    pub specks: u32,
    pub on: Option<String>,
    /// Corners (x, z) of where its specks are.
    pub low: Vec2,
    pub high: Vec2,
    pub area_m2: f32,
}

/// Marks the entities that [`RoomLayout::spawn`] makes for a room from a recipe with the id of
/// their [`Entry`].
#[derive(Component, Clone, Debug, PartialEq, Eq)]
pub struct Listed(pub String);

pub(crate) fn furniture_id(i: usize) -> String {
    format!("f{i}")
}

pub(crate) fn thing_id(i: usize) -> String {
    format!("t{i}")
}

pub(crate) fn garment_id(i: usize) -> String {
    format!("g{i}")
}

fn support_id(interior: &Interior, on: Support) -> Option<String> {
    match on {
        Support::Furniture(i, _) if !interior.furniture[i].is_mat() => Some(furniture_id(i)),
        _ => None,
    }
}

impl RoomLayout {
    /// The furniture, things and garments of a room from a recipe, as made. Empty for rooms from
    /// [`RoomLayout::generate`].
    pub fn entries(&self, objects: &Objects) -> Vec<Entry> {
        let objects = self.objects(objects);
        let Some(room) = &self.interior else {
            return Vec::new();
        };
        let belongs = |home: usize| {
            let home = &room.homes[home];
            Some(match home.on {
                Some((f, _)) => room.furniture[f].class.clone(),
                None => home.name.clone(),
            })
        };
        let mut entries = Vec::new();
        for (i, f) in room.furniture.iter().enumerate() {
            let open = match &f.look {
                Look::Built(b) if !b.moving.is_empty() => {
                    Some(room.open.iter().any(|o| o.furniture == Some(i)))
                }
                _ => None,
            };
            entries.push(Entry {
                id: furniture_id(i),
                class: f.class.clone(),
                at: f.rect.at,
                height_m: f.base_m,
                on: None,
                belongs: None,
                mess: false,
                open,
            });
        }
        for (i, t) in room.things.iter().enumerate() {
            entries.push(Entry {
                id: thing_id(i),
                class: objects.all[t.object].spec.class.clone(),
                at: t.pose.translation.xz(),
                height_m: t.pose.translation.y,
                on: support_id(room, t.on),
                belongs: belongs(t.belongs),
                mess: t.mess,
                open: None,
            });
        }
        for (i, g) in room.garments.iter().enumerate() {
            entries.push(Entry {
                id: garment_id(i),
                class: g.kind.class().into(),
                at: g.at.xz(),
                height_m: g.at.y,
                on: support_id(room, g.on),
                belongs: belongs(g.belongs),
                mess: g.mess,
                open: None,
            });
        }
        entries
    }

    /// The piece of furniture whose footprint holds `at` and whose top or a surface is just
    /// under it, for a thing that has been moved; `None` on the floor.
    pub fn support_at(&self, at: Vec3) -> Option<String> {
        let room = self.interior.as_ref()?;
        if at.y < 0.05 {
            return None;
        }
        room.furniture.iter().enumerate().find_map(|(i, f)| {
            let inside = f.rect.contains(at.xz()) && !f.is_mat();
            let low = f.base_m - 0.02;
            let high = f.base_m + f.height_m + 0.3;
            (inside && (low..high).contains(&at.y)).then(|| furniture_id(i))
        })
    }

    /// The dirt of each zone, from what [`RoomLayout::spawn`] scatters.
    pub fn dirt_patches(&self) -> Vec<Patch> {
        let Some(room) = &self.interior else {
            return Vec::new();
        };
        let mut patches = Vec::new();
        for (z, zone) in room.dirt_zones.iter().enumerate() {
            let mine = room.dirt.iter().filter(|s| s.zone == z);
            let (mut low, mut high) = (Vec2::splat(f32::MAX), Vec2::splat(f32::MIN));
            let (mut kg, mut specks) = (0.0, 0);
            for s in mine {
                low = low.min(s.low);
                high = high.max(s.high);
                kg += s.kg;
                specks += s.count;
            }
            if specks == 0 {
                continue;
            }
            patches.push(Patch {
                id: format!("d{z}"),
                name: zone.name.clone(),
                at: (low + high) / 2.0,
                radius_m: (high - low).length() / 2.0,
                kg,
                specks,
                on: support_id(room, zone.on),
                low,
                high,
                area_m2: zone.area_m2,
            });
        }
        patches
    }
}
