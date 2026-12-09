<h3 align="center">
	tankobon
</h3>

<p align="center"><em>a terminal reader for the manga and comics already on your disk</em></p>

The name comes from *tankōbon* (単行本), the Japanese term for a collected
single-volume edition. Point it at a library directory, open a folder of
pages and read them with vim-style keys, fit, zoom and pan.

## ( 乂˙-˙) Scope

tankobon reads local libraries only. Fetching or reading from websites,
online sources or manga platforms will never be added - if U want that,
look at a scraper-based reader instead.

## （•̀o•́）ง Installation

```sh
git clone https://github.com/identityapproved/tankobon
cd tankobon
cargo install --path .
```

Needs a Rust toolchain with edition 2024 support (1.85 or newer). Or skip the
install and run it from the checkout with `cargo run --release`.

## 『◡˘◡』゜☆ Usage

```sh
tankobon
```

On first run it opens a picker at `$HOME`: move to your library directory
and press `s` to save it. After that it starts in the library browser.

A volume or chapter is just a folder of images (`jpg`, `jpeg`, `png`,
`webp`, `gif`, `bmp`). Pages sort naturally, so `page2` comes before
`page10`, and hidden files are skipped. Archives like CBZ are not read yet.

## ( ･ω･)☞ Keys

| Mode | Keys |
| --- | --- |
| Browse | `j`/`k` move, `g`/`G` top/bottom, `Enter`/`l` open, `h` up, `q` quit |
| Setup | `j`/`k` move, `Enter` open, `h` up, `s` set library, `q` quit |
| View | `n`/`Space` next, `p` prev, `Home`/`End` first/last page |
| | `hjkl` pan, `gg`/`G` top/bottom, `f` fit width/height |
| | `+`/`-` zoom, `0` reset, `q`/`Esc` back, `Q` quit |

## ✎(°ω°)✐ Configuration

`$XDG_CONFIG_HOME/tankobon/config.toml` (default
`~/.config/tankobon/config.toml`):

```toml
library = "/path/to/manga"
# optional: cap the rendered page's long edge in pixels (faster sixel)
render_max_edge = 1600
# optional: gray levels for black-and-white pages on sixel (2-256,
# default 32); fewer is faster, more smooths gradients
sixel_gray_levels = 32
```

The picker writes `library` for U. A broken file falls back to defaults
instead of failing to start.

## (⌐■\_■) Terminals

Pages render through [ratatui-image](https://github.com/benjajaja/ratatui-image),
which asks the terminal what it supports and picks kitty, sixel or iTerm2
graphics. Anything else gets unicode halfblocks: readable layout, blurry
pages.

| Terminal | Protocol |
| --- | --- |
| [foot](https://codeberg.org/dnkl/foot) | sixel (what tankobon is tuned on) |
| [kitty](https://sw.kovidgoyal.net/kitty/), [Ghostty](https://ghostty.org) | kitty |
| [WezTerm](https://wezterm.org) | kitty, iTerm2, sixel |
| [Konsole](https://apps.kde.org/konsole/) | sixel, iTerm2 |

Black-and-white pages go out as a gray ramp and colour pages through a fixed
dithered palette, so sixel stays fast even on slow CPUs. Run it straight in
the terminal, not inside tmux.

## (•̀ᴗ•́)و Tests

```sh
cargo test
```

To time one render step on your own hardware with a real page:

```sh
TANKOBON_BENCH_IMG=~/manga/vol1/001.jpg \
  cargo test --release bench_pan -- --ignored --nocapture
```

## (◎\_◎;) Troubleshooting

`Error: Custom { kind: Other, error: Timeout(Timeout) }` at start means the
terminal never answered the graphics query. Start tankobon directly in a
graphics-capable terminal rather than through tmux, a detached session or a
pipe.

## ┌(;￣◇￣)┘ Versioning

This project follows [Semantic Versioning](https://semver.org).

- Pre-1.0 (`0.y.z`): the public surface is unstable. Minor bumps (`0.1` to
  `0.2`) may include breaking changes; patch bumps (`0.1.0` to `0.1.1`) are
  fixes only.
- `v0.1.0` is the initial scaffold.
- Releases are tagged `vMAJOR.MINOR.PATCH` on `main`.

Roadmap: v0.1 = flat directory scan + page view; v0.2 = nested chapter
hierarchy.

## (੭ˊᵕˋ)੭₎₎ Branching

- `main` - release/stable.
- `develop` - integration branch for ongoing work.
- `feature/*` - short-lived branches off `develop`.

## ヾ(•∇•)ﾉ✧ License

Apache-2.0. Check the [LICENSE](LICENSE) file for more details.
