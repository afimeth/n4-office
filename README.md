# n4-office · Open All Night

The New4 night office as a living desktop background: a native GPUI view on a Wayland
layer-shell surface. It runs standalone (`src/main.rs`, its own layer surface) or embedded in a
host shell's wallpaper window ([gplasma](https://github.com/afimeth/gplasma), feature `office`):
one process, one GPU context, and the host tells it when it is covered so it stops drawing at
full refresh rate.

What lives in it:

- **The fascia and the wall**: sign, clock, Fabric lamp, split-flap board, node windows, and
  live wall panes: terminals (`alacritty_terminal` VT parser + PTY, `src/term.rs`) and remote
  views over a small RFB/VNC client (`src/vnc.rs`: ZRLE, CopyRect, Raw, DesktopSize; input only
  while a pane holds focus, never in view-only mode).
- **The typist**: the man at the counter types when someone works. His activity signal
  (`src/activity.rs`) counts only real events: keys sent into a wall pane, PTY output, and
  system HID activity from the compositor's `ext-idle-notify-v1`, which is a yes/no only: no key
  codes, no content, no device access.
- **The dwarfs**: agent avatars that stroll the pavement, ring the bell when blocked and go to a
  desk while working, driven by read-only status projections.
- **Neo**, the office cat (a black longhair), the mail owl, the lights and a smoke break now and then.

Read-only by design: the office never writes operational state. Measured resource use is in
`PERF-20261203.md`.

## Run

```sh
cargo run --release              # standalone layer-shell background
N4_ASSETS=/path/to/assets ...    # assets directory override
```

Needs a Wayland compositor with `wlr-layer-shell` (KWin, sway, ...). Rust edition 2024.

## Notes

- This is the public edition. The private build also has a second cat; its sprites, bake tools
  and the two-screen link configuration are not included. Some module names (`kasim.rs`,
  `kasim_link.rs`) still carry his name: they hold the cat engine that Neo runs on, and
  `cat_dir()` falls back to whichever cat's assets are present.
- `kasim_link.rs` (a cat walking between two screens over HMAC-SHA256 datagrams) stays off
  without a config file.

License: AGPL-3.0-only.
