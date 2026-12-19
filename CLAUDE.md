# objects (Rust module)

Real objects and furnished rooms: beside `parts` in the root `docs/architecture.md`, uses `engine`.

This module follows the root `CLAUDE.md` (outside-in rule, conventions). Rules here add to it.

## Commands

- `go-task check`: must pass before every commit (fmt, clippy `-D warnings`, tests).
- `go-task fmt`: format.

## Rules

- The public API is what `README.md` documents. Update it in the same change as the code.
- Other modules are dependencies pinned by git tag or version, never path dependencies.
- Never commit meshes, textures or other downloads: only `tools/objects.toml` and `tools/sources.json`.
- Only CC0 and CC-BY sources; `pack.py` writes their credits. No glass: cameras can't simulate it.
- Performance-sensitive simulation goes into Bevy ECS systems; avoid per-entity allocation in hot loops.
- Simulation must stay deterministic for a given seed and run headless.
