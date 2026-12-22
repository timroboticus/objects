//! Rooms made from recipes, without a window: `cargo run --release --example rooms -- [type]
//! [seed] [--mess LEVEL] [--variety]` prints one; `--many N [--out DIR]` makes N of every type and writes a
//! contact sheet (`rooms.png`) and the share of rooms that pass each rule (`rules.txt`).

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Instant;

use bevy::prelude::*;
use image::{Rgb, RgbImage};
use objects::{
    FurnishConfig, Interior, Look, Objects, ROOM_TYPES, RULES, Recipe, RoomLayout, Support,
    Variation, check, default_folder, presence,
};

const CELL: u32 = 240;
const PER_ROW: usize = 8;

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let flag = |name: &str| {
        args.iter()
            .position(|a| a == name)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    let mess = flag("--mess")
        .map(|m| m.parse::<u8>().map_err(|e| e.to_string()))
        .transpose()?;
    let objects = Objects::load(&default_folder())?;
    let tries = flag("--tries")
        .map(|m| m.parse::<usize>().map_err(|e| e.to_string()))
        .transpose()?;
    let config = FurnishConfig {
        mess,
        tries: tries.unwrap_or(FurnishConfig::default().tries),
        variation: args
            .iter()
            .any(|a| a == "--variety")
            .then(Variation::default),
        ..default()
    };
    if let Some(n) = flag("--many") {
        let n: u64 = n
            .parse()
            .map_err(|e: std::num::ParseIntError| e.to_string())?;
        let out = PathBuf::from(flag("--out").unwrap_or_else(|| "artifacts/rooms".into()));
        return many(n, &out, &config, &objects);
    }
    let words: Vec<&String> = args
        .iter()
        .enumerate()
        .filter(|(i, a)| !a.starts_with("--") && (*i == 0 || !args[i - 1].starts_with("--")))
        .map(|(_, a)| a)
        .collect();
    let kind = words.first().map_or("living", |w| w.as_str());
    let seed: u64 = words
        .get(1)
        .map_or(Ok(0), |s| s.parse())
        .map_err(|e: std::num::ParseIntError| e.to_string())?;
    let recipe = Recipe::named(kind)?;
    let start = Instant::now();
    let room = RoomLayout::furnish(seed, &recipe, &config, &objects)?;
    let interior = room.interior.as_ref().expect("furnished");
    println!(
        "{kind} {seed}: {:.0} ms, {} tries",
        start.elapsed().as_secs_f64() * 1000.0,
        interior.tries
    );
    describe(interior, room.objects(&objects));
    for v in check(&room, &objects) {
        println!(
            "  {} {}: {}",
            v.rule,
            if v.must { "must" } else { "should" },
            v.what
        );
    }
    Ok(())
}

fn describe(room: &Interior, objects: &Objects) {
    let size = room.floor.size;
    println!(
        "  floor {:.2} x {:.2} m{}, ceiling {:.2}, mess {}, {} doors, {} windows",
        size.x,
        size.y,
        if room.floor.cut.is_some() { " (L)" } else { "" },
        room.ceiling_m,
        room.mess,
        room.doors.len(),
        room.windows.len()
    );
    let moving: usize = room
        .furniture
        .iter()
        .filter_map(|f| f.built())
        .map(|b| b.moving.len())
        .sum();
    println!(
        "  {} pieces of furniture with {moving} doors, drawers and lids, {} homes",
        room.furniture.len(),
        room.homes.len()
    );
    for f in &room.furniture {
        println!(
            "    {} ({}) at {:.2} {:.2}",
            f.name, f.class, f.rect.at.x, f.rect.at.y
        );
    }
    println!(
        "  {} things, {} clothes",
        room.things.len(),
        room.garments.len()
    );
    for t in &room.things {
        let home = &room.homes[t.belongs];
        println!(
            "    {} {} -> {}{}",
            t.item,
            objects.all[t.object].spec.id,
            home.name,
            if t.mess { "" } else { " (at home)" }
        );
    }
    let specks: u32 = room.dirt.iter().map(|s| s.count).sum();
    let grams: f32 = room.dirt.iter().map(|s| s.kg).sum::<f32>() * 1000.0;
    println!(
        "  dirt: {grams:.1} g as {specks} specks in {} zones",
        room.dirt_zones.len()
    );
}

fn many(n: u64, out: &PathBuf, config: &FurnishConfig, objects: &Objects) -> Result<(), String> {
    std::fs::create_dir_all(out).map_err(|e| e.to_string())?;
    let rows = ROOM_TYPES.len() as u32 * n.div_ceil(PER_ROW as u64).min(2) as u32;
    let mut sheet = RgbImage::from_pixel(CELL * PER_ROW as u32, CELL * rows, Rgb([255, 255, 255]));
    let mut report = String::from(
        "Rooms made from recipes: share of rooms that pass each rule, and time to make one.\n\n",
    );
    let mut row = 0;
    for kind in ROOM_TYPES {
        let recipe = Recipe::named(kind)?;
        let mut passed: HashMap<&str, u64> = HashMap::new();
        let mut times = Vec::new();
        let mut tries = Vec::new();
        let mut failed = 0;
        let mut counts = [0usize; 5];
        let mut made_rooms: Vec<Interior> = Vec::new();
        for seed in 0..n {
            let start = Instant::now();
            let room = match RoomLayout::furnish(seed, &recipe, config, objects) {
                Ok(room) => room,
                Err(e) => {
                    failed += 1;
                    eprintln!("{kind} {seed}: {e}");
                    continue;
                }
            };
            times.push(start.elapsed().as_secs_f64() * 1000.0);
            let interior = room.interior.as_ref().expect("furnished");
            tries.push(interior.tries);
            let broken: Vec<&str> = check(&room, objects).iter().map(|v| v.rule).collect();
            for (rule, _) in RULES {
                if !broken.contains(&rule) {
                    *passed.entry(rule).or_default() += 1;
                }
            }
            let moving: usize = interior
                .furniture
                .iter()
                .filter_map(|f| f.built())
                .map(|b| b.moving.len())
                .sum();
            for (c, v) in counts.iter_mut().zip([
                interior.furniture.len(),
                moving,
                interior.things.len(),
                interior.garments.len(),
                interior.dirt.iter().map(|s| s.count as usize).sum(),
            ]) {
                *c += v;
            }
            made_rooms.push(interior.clone());
            let k = seed as usize;
            if k < 2 * PER_ROW {
                let x = (k % PER_ROW) as u32 * CELL;
                let y = (row + (k / PER_ROW) as u32) * CELL;
                draw(&mut sheet, x, y, interior, room.objects(objects));
            }
        }
        row += n.div_ceil(PER_ROW as u64).min(2) as u32;
        times.sort_by(f64::total_cmp);
        let made = times.len().max(1) as f64;
        let mean = times.iter().sum::<f64>() / made;
        let p95 = times
            .get((times.len() * 95 / 100).min(times.len().saturating_sub(1)))
            .copied()
            .unwrap_or(0.0);
        let mean_tries = tries.iter().sum::<usize>() as f64 / made;
        report += &format!(
            "## {kind}\n\n{} of {n} made; {mean:.0} ms on average, 95 % within {p95:.0} ms, {mean_tries:.1} tries.\n",
            times.len()
        );
        report += &format!(
            "Per room: {:.1} pieces of furniture, {:.1} doors and drawers, {:.1} things, {:.1} clothes, {:.0} specks of dirt.\n\n",
            counts[0] as f64 / made,
            counts[1] as f64 / made,
            counts[2] as f64 / made,
            counts[3] as f64 / made,
            counts[4] as f64 / made
        );
        let _ = failed;
        let mut line = String::new();
        for (rule, must) in RULES {
            let share = *passed.get(rule).unwrap_or(&0) as f64 / made * 100.0;
            line += &format!("{rule}{} {share:.0}%  ", if must { "" } else { "*" });
        }
        report += &format!("{line}\n\n");
        let all: Vec<&Interior> = made_rooms.iter().collect();
        let mut low = Vec::new();
        report += "Placed / wanted, pieces (share of rooms) and mess (per room):\n";
        for p in presence(&recipe, &all) {
            report += &format!(
                "  {:<22} {:>5.2} / {:<5.2}{}\n",
                p.name,
                p.placed,
                p.wanted,
                if p.ok() { "" } else { "  low" }
            );
            if !p.ok() {
                low.push(p.name);
            }
        }
        report += &format!(
            "Presence ≥ 0.7 × wanted: {}\n\n",
            if low.is_empty() {
                "all".to_string()
            } else {
                format!("not {}", low.join(", "))
            }
        );
        println!("{kind}: {} of {n}, {mean:.0} ms", times.len());
    }
    report += "Rules marked * should hold; a room may break two of them.\n";
    sheet
        .save(out.join("rooms.png"))
        .map_err(|e| e.to_string())?;
    std::fs::write(out.join("rules.txt"), &report).map_err(|e| e.to_string())?;
    print!("{report}");
    println!(
        "wrote {} and {}",
        out.join("rooms.png").display(),
        out.join("rules.txt").display()
    );
    Ok(())
}

/// The room from above, north up, in a cell of the sheet.
fn draw(img: &mut RgbImage, x0: u32, y0: u32, room: &Interior, objects: &Objects) {
    let size = room.floor.size;
    let scale = (CELL as f32 - 16.0) / size.max_element().max(1.0);
    let to = |p: Vec2| -> (i32, i32) {
        (
            x0 as i32 + CELL as i32 / 2 + (p.x * scale) as i32,
            y0 as i32 + CELL as i32 / 2 + (p.y * scale) as i32,
        )
    };
    let mut put = |img: &mut RgbImage, p: Vec2, c: [u8; 3]| {
        let (x, y) = to(p);
        if x >= x0 as i32 && y >= y0 as i32 && x < (x0 + CELL) as i32 && y < (y0 + CELL) as i32 {
            img.put_pixel(x as u32, y as u32, Rgb(c));
        }
    };
    let step = 0.5 / scale;
    let fill = |img: &mut RgbImage,
                rect: &objects::Rect,
                c: [u8; 3],
                put: &mut dyn FnMut(&mut RgbImage, Vec2, [u8; 3])| {
        for p in rect.samples(step) {
            put(img, p, c);
        }
    };
    let s = size / 2.0;
    let mut x = -s.x;
    while x <= s.x {
        let mut z = -s.y;
        while z <= s.y {
            let p = Vec2::new(x, z);
            if room.floor.holds(p, 0.0) {
                put(img, p, [235, 230, 220]);
            }
            z += step;
        }
        x += step;
    }
    for f in room.furniture.iter().filter(|f| f.is_mat()) {
        fill(img, &f.rect, [225, 180, 170], &mut put);
    }
    for s in &room.dirt {
        let c = s.low + (s.high - s.low) / 2.0;
        if matches!(s.on, Support::Floor | Support::Rug(_)) && s.count > 0 {
            put(img, c, [190, 160, 60]);
        }
    }
    for f in room.furniture.iter().filter(|f| !f.is_mat()) {
        let c = match f.look {
            Look::Built(_) if f.base_m >= 1.0 => [200, 200, 230],
            Look::Built(_) => [150, 110, 70],
            _ => [90, 90, 100],
        };
        fill(img, &f.rect, c, &mut put);
    }
    for t in &room.things {
        fill(img, &t.rect, [40, 160, 60], &mut put);
    }
    for g in &room.garments {
        fill(img, &g.rect, [150, 60, 170], &mut put);
    }
    for w in &room.walls {
        let n = (w.length() / step) as usize;
        for i in 0..=n {
            for k in 0..3 {
                put(
                    img,
                    w.at(i as f32 * step) - w.inward() * k as f32 * step,
                    [30, 30, 30],
                );
            }
        }
    }
    for o in &room.windows {
        let w = room.walls[o.wall];
        let n = (o.width_m / step) as usize;
        for i in 0..=n {
            for k in 0..3 {
                put(
                    img,
                    w.at(o.along_m - o.width_m / 2.0 + i as f32 * step)
                        - w.inward() * k as f32 * step,
                    [80, 150, 230],
                );
            }
        }
    }
    for d in &room.doors {
        let w = room.walls[d.wall];
        let n = (d.width_m / step) as usize;
        for i in 0..=n {
            for k in 0..3 {
                put(
                    img,
                    w.at(d.along_m - d.width_m / 2.0 + i as f32 * step)
                        - w.inward() * k as f32 * step,
                    [235, 230, 220],
                );
            }
        }
        if let Some(sweep) = d.sweep(&room.walls) {
            for p in sweep.samples() {
                if (p - sweep.hinge).length() > sweep.radius - 2.0 * step {
                    put(img, p, [200, 60, 60]);
                }
            }
        }
    }
    let _ = objects;
}
