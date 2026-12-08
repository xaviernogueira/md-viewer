# mdv

A fast markdown **viewer** for Linux. Edit in your editor, view here: the window live-reloads on save.

- GFM: tables, task lists, footnotes, strikethrough, autolinks, alerts (`> [!NOTE]`), front matter hidden
- Syntax highlighting (syntect), Mermaid diagrams, LaTeX math (`$…$`, `$$…$$`, ```` ```math ````)
- Colour schemes: any [tinted-theming](https://github.com/tinted-theming/schemes) base16/base24 scheme — UI, code and diagrams all follow it
- Offline: mermaid/KaTeX are bundled and only loaded when a document uses them
- Raw HTML works (`<details>`, `<img align>`), but scripts in documents never run (CSP)

## Install (Fedora)

```sh
sudo dnf install webkit2gtk4.1-devel
./install.sh        # builds, installs ~/.local/bin/mdv, sets it as default for text/markdown
```

## Use

`mdv FILE.md`

| key | action |
|-----|--------|
| `j` `k` / `d` `u` / `space` | scroll line / half page / page |
| `g` `G` | top / bottom |
| `t` `T` | next / previous favourite theme |
| `o` | pin / unpin the outline (hover the thin rail to peek; side switch in View menu) |
| `+` `-` `0` | zoom |
| `r` | reload |
| `q` `Esc` / Ctrl+W | close window |

Menu bar: File (Open, Reload, Close), View (Back/Forward, zoom, outline), Theme (favourites, All Themes, import).
Links to other `.md` files open in the same window (Back/Forward work); everything else opens with `xdg-open`.

## Themes

Two built in (Catppuccin Mocha/Latte). Add more by dropping scheme `.yaml` files in `~/.config/mdv/themes/` —
or grab all ~600 at once:

```sh
git clone --depth 1 https://github.com/tinted-theming/schemes ~/.config/mdv/themes/tinted
```

**Theme → Import Theme Files…** copies schemes in and adds them to your favourites. Favourites sit at the
top of the Theme menu as a checklist (★ adds/removes the current one); everything else is under **All Themes**.
`t`/`T` cycle through favourites. Settings live in `~/.config/mdv/` (`theme`, `favorites`, `outline`).

## How it opens fast

`mdv` is a tiny client (360 KB, std only, ~1 ms): it passes the path over a Unix socket to `mdv-server`
and exits. The first `mdv` starts the server; it exits after 10 minutes with no windows open
(`MDV_IDLE_SECS=N` overrides, 0 = stay resident). While running it keeps a **hidden, pre-warmed window** whose WebKit process is running and whose page shell
(CSS + JS) is already parsed. Opening a file renders it (~1-5 ms), injects it into that window without a
navigation, and shows it; a new spare is prepared after first paint.

Measured on Fedora 44 / GNOME, time from running `mdv FILE` to painted text (`MDV_BENCH=1 mdv FILE`):

| | |
|---|---|
| warm (server running) | ~90-120 ms: almost all of it GTK/WebKit mapping a new window |
| cold (no server) | ~330 ms: process start 28, GTK 30, window 60, WebKit processes ~130, first paint ~85 |

Other startup details:
- Big files: the first ~32 KB is rendered for first paint, the rest right after.
- Mermaid/KaTeX load after the first frame, so text never waits for them.
- One shared WebKit context: one network process for all windows.
- `WEBKIT_DISABLE_DMABUF_RENDERER=1` is set unless you set it (≈100 ms faster first frames here,
  ~1.8x CPU while scrolling). `WEBKIT_DISABLE_DMABUF_RENDERER=0` opts out.

Cost: the server with its spare window uses ~200 MB (PSS) while running; each open window ~140 MB.
`pkill -x mdv-server` stops it early.

## Notes

- `q` / Ctrl+W closes a window; the server exits 10 minutes after the last one.
- Bundled: mermaid 12.4.1, KaTeX 0.19.1 (MIT, see `assets/vendor/`).
