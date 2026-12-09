# tankobon

A terminal manga/comic volume reader (TUI). Pick a directory, scan it for
pages, and read them in the terminal with vim-style keybindings and the kitty
graphics protocol for image rendering.

The name comes from *tankōbon* (単行本), the Japanese term for a collected
single-volume edition.

## Status

Working v0.1: browse a library directory, open a folder of pages and read
them with fit, zoom and pan. Pages render through ratatui-image (kitty,
sixel, iTerm2 or halfblocks, picked by querying the terminal) and the
neighbouring pages are decoded on a background thread.

## Build & run

```
cargo run --release
```

On first run tankobon opens a picker at `$HOME`: move to your library
directory and press `s` to save it. The choice is stored in
`$XDG_CONFIG_HOME/tankobon/config.toml` (default
`~/.config/tankobon/config.toml`):

```toml
library = "/path/to/manga"
# optional: cap the rendered page's long edge in pixels (faster sixel)
render_max_edge = 1600
```

## Keys

| Mode | Keys |
| --- | --- |
| Browse | `j`/`k` move, `g`/`G` top/bottom, `Enter`/`l` open, `h` up, `q` quit |
| Setup | `j`/`k` move, `Enter` open, `h` up, `s` set library, `q` quit |
| View | `n`/`Space` next, `p` prev, `Home`/`End` first/last page |
| | `hjkl` pan, `gg`/`G` top/bottom, `f` fit width/height |
| | `+`/`-` zoom, `0` reset, `q`/`Esc` back, `Q` quit |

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
