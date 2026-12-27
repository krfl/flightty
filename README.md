# flightty

A physics-based FPV drone simulator that runs in the terminal. Written in Rust.

![flightty](https://img.shields.io/badge/rust-terminal--sim-orange)

![screenshot](screenshot.png)

## Features

- **Physics simulation**: the drone is a rigid body with four motors, and a Betaflight style flight controller (rate PID, airmode, TPA, I term relax) flies it with rates you can copy from the configurator. Prop thrust drops off as air comes through the props faster, and spinning props add drag when air crosses them sideways. Hits bounce and tumble the drone or crash it, depending on how hard they are
- **Drone profiles**: a 5 inch, a 3 inch and a tinywhoop, each modelled on a real build (ItsFPV ERA 5, RATE S30 Pro and BetaFPV Air65 II) with its own weight, inertia, motors, props, drag, Betaflight tune, camera tilt and field of view. Swap with `N`, the choice is remembered
- **Two render modes**: HalfBlock (unicode characters, works everywhere) and Kitty Graphics Protocol (real pixels, double-buffered)
- **Auto-detection**: asks the terminal at startup whether it supports Kitty graphics and uses it if so
- **Radio controller support**: plug in a RadioMaster TX16S/TX15 or any USB gamepad (PS5, Xbox) via `gilrs`
- **Controller setup**: a wizard asks you to move one stick at a time, finds the channel and its direction on its own and shows both sticks live while you check the result. Mappings are saved per controller name and loaded on connect
- **Keyboard controls**: smoothed analog-style input from binary keys
- **Procedural courses**: every map has a seed and the same seed always builds the same map. A race line loops round it with gates, raised gates, ladders, a window in a wall, arches and a tunnel, all facing along the line. Freestyle spots sit on their own ground beside it: a gutted building, shipping containers, twin towers, a scaffold to dive, a table to fly under, kickers, poles and trees
- **Collision detection**: the drone hits the real shape of everything on the course, turned the way it is drawn. Slow contact bounces and tumbles, fast contact crashes
- **HUD**: drawn in the menu's look and kept small and to the edges so the middle stays open for gates. It shows the time since takeoff, the drone's name, throttle, speed, altitude, g load and both sticks, with a small crosshair and an amber diamond on the race line ahead that settles into the next gate's opening, or an arrow at the side when it is off to a side or behind. `V` turns it off and on. On the pad, before a radio arms and after a crash, a card in the middle says what is going on and the strip along the bottom shows the keys to carry on
- **Sky gradient and fog**: horizon-to-zenith sky gradient with distance-based fog
- **Music**: an embedded Ogg Vorbis soundtrack. `[` and `]` change track, `M` pauses it and the game remembers whether it was off
- **Near-plane clipping**: Sutherland-Hodgman triangle clipping for close-up rendering
- **Frustum culling**: bounding sphere culling skips off-screen meshes
- **Menu**: a camera flies the current map behind it. The first page picks the drone and the map seed, either rolling a new one, going back to the last one or typing one in. Radio setup, music and render mode live under Settings. A radio can drive the menu too, and a strip along the bottom names the keys or radio controls for the picked row

## Controls

### Keyboard

| Key | Action |
|-----|--------|
| `W` / `S` | Throttle up / down |
| `A` / `D` | Yaw left / right |
| `I` / `K` | Pitch forward / back |
| `J` / `L` | Roll left / right |
| `R` | Reset after crash |
| `N` | Next drone (also in the menu) |
| `Tab` | Toggle render mode |
| `V` | HUD off and on |
| `M` | Music off and on (also in the menu) |
| `[` / `]` | Previous / next track (also in the menu) |
| `Esc` | Back to menu |

In the menu the arrow keys, `W`/`A`/`S`/`D` or vim's `H`/`J`/`K`/`L` move and change values and `Enter` picks. On Map Seed, right rolls a new map, left brings back the last one and typing digits then `Enter` loads that seed. `N` changes the drone, `M` toggles music, `[` and `]` change track and `Tab` switches render mode from anywhere in the menu. `Esc` leaves Settings.

### Radio Controller / Gamepad

Plug in via USB. Default Mode 2 mapping:
- Left stick Y = throttle, X = yaw
- Right stick Y = pitch, X = roll

If the sticks don't match, pick Radio under Settings in the menu. It asks for throttle, yaw, pitch and roll in turn and you just move each one. In the menu the right stick moves and changes values, and any button or switch picks. The radio's name shows at the top right of the menu while it is connected. A flight with a radio starts disarmed until the throttle has been all the way down, and the HUD shows the throttle against the arming point until it is.

## Build & Run

```sh
cargo run --release
```

## Render Modes

**HalfBlock** uses `▀` characters with foreground/background colors. Works in any terminal with truecolor support.

**Kitty Graphics Protocol** sends real pixel data to the terminal. Double-buffered for flicker-free rendering. Auto-selected when the terminal answers the protocol's support query, as [Kitty](https://sw.kovidgoyal.net/kitty/), [WezTerm](https://wezfurlong.org/wezterm/), [Ghostty](https://ghostty.org/) and Rex do. If the terminal doesn't reply at all, flightty falls back to guessing from `TERM` and `TERM_PROGRAM`. Reduce your terminal font size for higher resolution.

## Music

Music crafted specifically for this game.

The masters are kept out of git. To change a track, put the WAV in `assets/music` as `Track N.wav` and run `scripts/encode-music.sh`, which needs `oggenc` from vorbis-tools. It writes the `NN.ogg` files the game embeds. A new track also needs a line in `TRACKS` in `src/audio/music.rs` and the length of `TRACKS` raised by one.

## Dependencies

- [ratatui](https://ratatui.rs/) + [crossterm](https://docs.rs/crossterm/) for terminal UI
- [nalgebra](https://nalgebra.org/) for linear algebra, quaternions, projections
- [rapier](https://rapier.rs/) for rigid body motion and collisions
- [gilrs](https://gitlab.com/gilrs-project/gilrs) for gamepad/joystick input
- [rodio](https://docs.rs/rodio/) for audio playback
- [base64](https://docs.rs/base64/) for Kitty graphics protocol encoding
- [rand](https://docs.rs/rand/) for procedural course generation
