# russy

Terminal music player written in Rust (ratatui + ratatui-image + crossterm). 
Built because I wanted something like cmus with album art. 
Only tested on OSX, but should be Unix friendly.

Features:
- Vim bindings
- Search and command modes
- Album artwork display, works best with kitty term
- MPV backend

## Requirements

- Rust toolchain (`cargo`)
- `mpv` available on your `PATH`
  - Optional: set `MPV_BIN` to a custom binary path
  - Optional: set `RUSSY_MPV_USE_CONFIG=1` to let MPV load user config

## Run

```bash
cargo run --release
```

## Install

From a local clone:

```bash
cargo install --path .
```

Add your music library from command mode:

1. Press `:`
2. Run `add <path-to-music-folder>`

Library metadata is cached in `~/.config/russy/russy_library.bin`.
UI state (layout and selected artist/album/track position) is saved in `~/.config/russy/russy_state.json`.

## Keybinds

### Global

| Key | Action |
| --- | --- |
| `q` | Quit |
| `Tab` / `Shift+Tab` | Cycle active pane forward/back |
| `k` / `j` | Move selection up/down |
| `K` / `J` | Move selection up/down by 10 |
| `Enter` | Activate selection (drill into list / play track) |
| `c` or `Space` | Toggle pause |
| `[` / `]` | Previous / next track |
| `↑` / `↓` | Volume up/down by 5 |
| `←` / `→` | Seek -10s / +10s |
| `r` | Reset to default sorted view and first position |
| `1` | Full layout |
| `2` | Tracks + artwork layout |
| `3` | Artwork-only layout |
| `s` | Shuffle artists |
| `/` | Enter search mode |
| `:` | Enter command mode |

### Search mode

| Key | Action |
| --- | --- |
| `Esc` | Exit search mode |
| `Enter` | Apply search query |
| `Backspace` | Delete character |
| Any character | Append to query |
| `n` / `N` | Next / previous search result (after a query is active) |

### Command mode

| Key | Action |
| --- | --- |
| `Esc` | Exit command mode |
| `Enter` | Execute command |
| `Tab` | Autocomplete path for `add ...` |
| `Backspace` | Delete character |
| Any character | Append to command |

Supported commands:
- `add <path>`: Scan a folder and load/update the library index
- `clear`: Remove cached index and clear the in-memory library

## Notes

- Supported audio extensions include: `mp3`, `flac`, `wav`, `m4a`, `aac`, `ogg`, `opus`, `wma`, `aiff`, `alac`.
- Searches for album art in the album directory, then uses song metadata if none found.
