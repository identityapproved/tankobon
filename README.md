<h3 align="center">
	tankobon
</h3>

<p align="center"><em>a terminal reader for the manga and comics already on your disk</em></p>

The name comes from *tankōbon* (単行本), the Japanese term for a collected
single-volume edition. Point it at a library directory, open a folder of
pages and read them with vim-style keys, fit, zoom and pan.

## (≧▽≦) Preview

<div align="center">
	<img src="assets/dashboard.png" alt="dashboard with recent reads and bookmarks" width="49%" />
	<img src="assets/options.png" alt="options screen" width="49%" />
	<br />
	<img src="assets/library.png" alt="library list with a colour cover in the preview pane" width="49%" />
	<img src="assets/page.png" alt="black-and-white page in the preview pane" width="49%" />
</div>

The manga is *Ubunchu!* by [Hiroshi Seo](https://seotch.wordpress.com/ubunchu/),
published by ASCII MEDIA WORKS Inc. and licensed
[CC BY-NC 3.0](https://creativecommons.org/licenses/by-nc/3.0/). Chapter 8 in
English: translation Jason Moofang, TL check Anton Ekblad, SySy and Vince
Cheng, typesetting Vince Cheng.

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
tankobon ~/manga/some-volume
tankobon ~/manga/some-volume/012.png
```

On first run it opens a picker at `$HOME`: move to your library directory
and press `s` to save it. After that it starts on the dashboard, where `b`
opens the library and `s` opens Options.

`o` on the dashboard opens a browser for folders outside the library. It
starts at `$HOME`, can climb up to `/`, and comes back to where U left it.
A path on the command line opens straight into View: a folder at its saved
page, an image at that page. A folder without pages opens in that browser.

On a terminal 100 columns or wider, the lists get a preview on the right
half: the selected page, or the first page of the selected folder. A folder
that only holds other folders shows no preview.

Options changes the settings below live and saves them to `config.toml`
right away: the preview, the fit a folder opens with, preloaded pages, max
render edge, sixel gray levels and the graphics protocol (`auto` or forced).

Lists remember their place like [yazi](https://github.com/sxyazi/yazi):
the cursor goes back to where it was in every folder, `h` lands on the
folder U came from, and Library and Open each reopen in the folder U left.

It remembers the last page of every folder U read: `c` continues the
newest one, the dashboard lists the last five (`1`-`5` open them), `r`
shows the whole history, and opening a folder U read before jumps back to
its page. Folders show `p.12/40` or `done` in the list. The history lives
in `$XDG_STATE_HOME/tankobon/history.toml` (default
`~/.local/state/tankobon/history.toml`).

In View `m` bookmarks the page and `M` the whole volume; the same key
removes it again. `m` on the dashboard lists them all, and the newest three
show there too when the terminal is tall enough. Bookmarks never expire and
live in `bookmarks.toml` next to the history.

In View `]` and `[` jump to the next or previous chapter, the sibling
folders in list order, and `n`/`p` roll over into them at a chapter's
ends. Chapters stop at the library root.

A volume or chapter is just a folder of images (`jpg`, `jpeg`, `png`,
`webp`, `gif`, `bmp`). Pages sort naturally, so `page2` comes before
`page10`, and hidden files are skipped. Archives like CBZ are not read yet.

## ( ･ω･)☞ Keys

| Mode | Keys |
| --- | --- |
| Dashboard | `j`/`k` move, `Enter`/`l` open, `c` continue, `b` library |
| | `o` open any folder, `r` recent, `m` bookmarks, `s` options |
| | `1`-`5` open a recent read, `q`/`Q` quit |
| Recent | `j`/`k` move, `Enter`/`l` open, `q`/`Esc` dashboard, `Q` quit |
| Bookmarks | same as Recent, `d` delete |
| Browse | `j`/`k` move, `g`/`G` top/bottom, `Enter`/`l` open, `h` up |
| | `q`/`Esc` dashboard, `Q` quit |
| Open | same as Browse, but `h` climbs up to `/` |
| Options | `j`/`k` move, `l`/`Enter` next value, `h` previous, `r` reset |
| | `q`/`Esc` dashboard, `Q` quit |
| Setup | `j`/`k` move, `Enter` open, `h` up, `s` set library |
| | `q`/`Esc` dashboard, `Q` quit |
| View | `n`/`Space` next, `p` prev, `Home`/`End` first/last page |
| | `]`/`[` next/prev chapter (sibling folder) |
| | `m` bookmark page, `M` bookmark volume |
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
# optional: the rest default as shown; Options sets them all for U
preview = true
fit = "height"       # or "width"
preload = 2          # pages decoded ahead and behind
protocol = "sixel"   # unset = detect; kitty, iterm2, halfblocks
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

Run it straight in the terminal, not inside tmux.

## (•̀ᴗ•́)و Tests

```sh
cargo test
```

The benchmark has its own command, see Performance.

## ( ゚∀゚)ε=ε=ε= Performance

Sixel is the slow protocol, so tankobon encodes it itself instead of leaving
it to ratatui-image: black-and-white pages go out as a gray ramp, colour
pages through a palette built once per page. Resize and encode run on a worker
thread, held keys are coalesced into one render, and the page scaled for the
current zoom is cached while U are idle, so a pan is just a crop.

### (◕‿◕)b Options

In rough order of impact on sixel:

- `sixel_gray_levels` - colours per black-and-white page. The default 32
  covers line art and screentone. On the machine below a pan step takes
  47 / 58 / 72 ms at 16 / 32 / 64 levels; fewer levels also send less data
  for the terminal to parse.
- `render_max_edge` - caps the encoded long edge in pixels. Mostly useful on
  big windows; with the encoders above most machines no longer need it.
- the terminal - kitty and iTerm2 graphics skip sixel entirely and are faster
  still for colour.

### (⊙\_☉) Benchmarks

One render step (compose + encode) on a 1800x1000 px window, page scaled to
1600x2400 and fit to width. Mean and standard deviation of 10 runs, version
0.1.0. "Old path" is the pre-worker pipeline: crop, Triangle resize and
ratatui-image's sixel encode, the same for every step. Terminal draw time is
not included.

<table>
  <thead>
    <tr>
      <th colspan=2 rowspan=2/>
      <th colspan=4> Step </th>
    </tr>
    <tr>
      <th> new page </th>
      <th> pan </th>
      <th> zoom </th>
      <th> old path </th>
    </tr>
  </thead>
  <tbody>
    <tr>
      <th rowspan=2> Pentium N3540 <br> 4 cores, 2.16 GHz </th>
      <th> gray page </th>
      <td align=right> 87ms ± 4ms </td>
      <td align=right> 60ms ± 2ms </td>
      <td align=right> 83ms ± 3ms </td>
      <td align=right> 1553ms ± 50ms </td>
    </tr>
    <tr>
      <th> colour page </th>
      <td align=right> 149ms ± 13ms </td>
      <td align=right> 72ms ± 3ms </td>
      <td align=right> 110ms ± 7ms </td>
      <td align=right> 10338ms ± 711ms </td>
    </tr>
  </tbody>
</table>

To add a row for your machine, run it once with a black-and-white page and
once with a colour one:

```sh
TANKOBON_BENCH_IMG=~/manga/vol1/001.jpg \
  cargo test --release bench_pan -- --ignored --nocapture
```

## (◎\_◎;) Troubleshooting

`Error: Custom { kind: Other, error: Timeout(Timeout) }` at start means the
terminal never answered the graphics query. Start tankobon directly in a
graphics-capable terminal rather than through tmux, a detached session or a
pipe.

For anything else run `tankobon --debug`: it logs the detected terminal,
every decode and render with timings, and errors to
`~/.local/state/tankobon/debug.log`, fresh each run. The log has your file
paths in it, so look it over before sharing.

## ヾ(•∇•)ﾉ✧ License

Apache-2.0. Check the [LICENSE](LICENSE) file for more details. The manga
in the `assets/library.png` and `assets/page.png` screenshots is not covered
by it and stays CC BY-NC 3.0, credited under Preview above.
