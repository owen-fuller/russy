# russy

Terminal music player written in Rust (`ratatui` + `crossterm`) with:
- Artist / album / track navigation
- Search and command modes
- Album artwork display
- MPV-backed playback controls

## Requirements

- Rust toolchain (`cargo`)
- `mpv` available on your `PATH`
  - Optional: set `MPV_BIN` to a custom binary path
  - Optional: set `RUSSY_MPV_USE_CONFIG=1` to let MPV load user config

## Run

```bash
cargo run --release
```

On first run (or any time), add your music library from command mode:

1. Press `:`
2. Run `add <path-to-music-folder>`

The app caches library metadata in `music_library_index.bin`.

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

- While the library is loading, only `q` is handled.
- Supported audio extensions include: `mp3`, `flac`, `wav`, `m4a`, `aac`, `ogg`, `opus`, `wma`, `aiff`, `alac`.
