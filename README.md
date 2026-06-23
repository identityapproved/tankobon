# tankobon

A terminal manga/comic volume reader (TUI). Pick a directory, scan it for
pages, and read them in the terminal with vim-style keybindings and the kitty
graphics protocol for image rendering.

The name comes from *tankōbon* (単行本), the Japanese term for a collected
single-volume edition.

## Status

Early scaffold. v0.1 targets a flat scan of a chosen directory plus a page
viewer. The TUI stack (ratatui, crossterm, ratatui-image) lands on the first
feature branch.

## Build & run

```
cargo run
```

## Versioning

This project follows [Semantic Versioning](https://semver.org).

- Pre-1.0 (`0.y.z`): the public surface is unstable. Minor bumps (`0.1` → `0.2`)
  may include breaking changes; patch bumps (`0.1.0` → `0.1.1`) are fixes only.
- `v0.1.0` is the initial scaffold.
- Releases are tagged `vMAJOR.MINOR.PATCH` on `main`.

Roadmap: v0.1 = flat directory scan + page view; v0.2 = nested chapter
hierarchy.

## Branching

- `main` — release/stable.
- `develop` — integration branch for ongoing work.
- `feature/*` — short-lived branches off `develop`.

## License

Apache-2.0. See [LICENSE](LICENSE).
