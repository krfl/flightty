# flightty

An FPV drone simulator that runs in your terminal.

You fly a 5 inch, a 3 inch or a tinywhoop through a course of gates, pipes, buildings and freestyle spots, with the keyboard or with your own radio over USB. The drones are rigid bodies with four motors, flown by a Betaflight style flight controller using the rates and PIDs from real builds. Everything is drawn in the terminal, either with half block characters or with real pixels in terminals that support the Kitty graphics protocol.

![Flying the 5 inch toward office blocks, with a ladder gate off to the left](screenshots/flight.png)

![The menu with the 5 inch on its pad](screenshots/menu.png)

## Getting started

You need [Rust](https://rustup.rs/) and a terminal with truecolor support. Then install flightty with:

```sh
cargo install --locked --git https://github.com/krfl/flightty
flightty
```

Or from a clone:

```sh
cargo run --release
```

On Linux the audio and gamepad libraries need their development packages first. On Debian and Ubuntu that's `sudo apt install pkg-config libasound2-dev libudev-dev`. flightty is developed on macOS.

A bigger terminal window with a smaller font gives you a sharper picture, since the picture gets more pixels the more rows and columns the terminal has. Anything from about 100x30 works.

On a Mac, don't play in the Terminal app that comes with macOS. See [Terminals](#terminals) for ones that work.

## Flying

The menu opens over a camera flying the current course. Pick FLY to take off from the start pad. Esc brings you back to the menu.

The drones fly in rate mode, also called acro, like most real FPV quads. The sticks set how fast the drone turns, not how far it tilts, so nothing levels it out for you. Let go of the sticks and it holds whatever angle it's at and keeps flying that way.

A hard hit crashes the drone. A card shows how fast you hit, your top speed and the most g you pulled, and `R` puts you back on the pad.

For a first flight, try the tinywhoop in the playground close to the start, then follow the amber diamond round the race line.

### Keyboard

| Key | In flight |
|-----|-----------|
| `W` / `S` | Throttle up / down |
| `A` / `D` | Yaw left / right |
| `I` / `K` | Pitch forward / back |
| `J` / `L` | Roll left / right |
| `R` | Reset to the start pad |
| `N` | Next drone |
| `V` | Analog or digital video |
| `M` | Music off and on |
| `[` / `]` | Previous / next track (a few seconds into a track, `[` starts it over) |
| `Tab` | Switch render mode |
| `Esc` | Back to the menu |

The throttle stays where you leave it. `W` and `S` move it up and down and it doesn't spring back. The 5 inch and 3 inch hover at about a fifth throttle and the tinywhoop at about a third. On the keyboard there's nothing to arm, so just add throttle to take off.

In the menu, the arrow keys, `W` `A` `S` `D` or vim's `H` `J` `K` `L` move and change values, and `Enter` picks. `N`, `V`, `M`, `[`, `]` and `Tab` work there too. A strip along the bottom of the menu always shows the keys for the row you're on.

The sticks need to know when you let go of a key, and some terminals, like the Terminal app on macOS, never say. There flightty has to guess, so a tap gives a small nudge and a held key only pushes the stick all the way once key repeat starts.

### Radio

Plug your radio in over USB and pick USB joystick mode when it asks (on EdgeTX that's "USB Joystick (HID)"). Gamepads like a PS5 or Xbox controller work too, though their left stick springs back to the middle, which is half throttle. flightty expects Mode 2: throttle and yaw on the left stick, pitch and roll on the right.

If the sticks don't match, open Settings, then Radio, and move each stick when it asks. It finds the channel and its direction on its own and shows both sticks live so you can check before saving. The mapping is saved for that radio and loaded whenever it's plugged in.

With a radio, each flight starts disarmed. Pull the throttle all the way down to arm. The radio's right stick also moves through the menu. Any button picks, and so does a switch the radio sends as a button.

## What's in it

**Drones.** The 5 inch is modeled on an ItsFPV ERA 5 on 6S (720 g), the 3 inch on a RATE S30 Pro on 4S (244 g) and the tinywhoop on a BetaFPV Air65 II on 1S (26 g). Each has its own weight, inertia, motors, props, drag, camera tilt and field of view, and its Betaflight rates, PIDs, TPA and dynamic idle are copied from a real config. With the tinywhoop the whole course is built half again as big, and a little bigger with the 3 inch, so each drone feels its size. Your choice is remembered.

**Physics.** The drone is a rigid body moved by [rapier](https://rapier.rs/). Four motors spool up and down with their own lag, and a rate controller with feedforward, airmode, TPA and I term relax turns your sticks into motor commands at 1 kHz. Thrust falls off as air comes through the props faster, and spinning props drag when air crosses them sideways. Light hits bounce and tumble the drone and hard ones crash it.

**Courses.** Every course is built from a map seed, and the same seed always builds the same course, so you can share one by its number. A race line about three quarters of a kilometre long loops round the course. It runs through big pipes and under road bridges, and it goes in one window of a building and out the other. Along the way there are large frames, plain and raised gates, ladders, a window in a wall, arches and a tunnel, all facing the way you fly. Freestyle spots sit beside it. The three biggest are a parking garage with a ramp up to each deck, a building site and an old warehouse. The building site has a concrete frame with a lift shaft to dive, scaffolding and a tower crane, and the warehouse has gaps in the roof, racks to fly between and a hollow chimney. Around them are office blocks with windows on every floor, pipe yards, a gutted building, shipping containers, twin towers, a scaffold to dive, a table to fly under, kickers, poles and trees. Close to the start there's a fenced playground for the tinywhoop: swings, a slide, a climbing frame, monkey bars, a playhouse to fly in the door and out the window, a crawl tube, a row of tyres and a loop of small gates round the middle. In the menu you can roll a new seed, go back to the last one or type one in.

**HUD.** The time since takeoff, throttle, speed, altitude, g load and both sticks sit at the edges so the middle stays clear for gates. An amber diamond marks the race line ahead and settles into the next gate's opening, and an arrow at the edge points back to the line when it's out of view.

**Video.** Analog video has a little snow all the time, and the picture breaks up more the further you fly from the start pad. Digital, the default, gives a clean picture. Pick one in Settings or switch with `V` at any time.

**Music.** Six tracks made for the game with Suno, playing in order from a random one.

## Terminals

flightty draws in one of two ways, and `Tab` switches between them.

Half block mode uses `▀` characters with a foreground and a background color, so each character cell is two pixels. It works in any terminal with truecolor support.

Kitty graphics mode sends real pixels to the terminal, double buffered so it doesn't flicker. flightty asks the terminal at startup whether it supports the protocol and uses it if so. [Kitty](https://sw.kovidgoyal.net/kitty/), [WezTerm](https://wezfurlong.org/wezterm/), [Ghostty](https://ghostty.org/) and [Rex](https://www.superlogical.com/rex) all do.

When the terminal runs on the same computer and can read pictures from shared memory, flightty hands each frame over that way instead of compressing it and sending it through the terminal. Kitty, Ghostty and Rex can. In Kitty and Ghostty that saves several milliseconds a frame. Rex is a little slower this way for now.

flightty redraws the whole picture every frame, so use a terminal that draws with the GPU.

Don't use the Terminal app that comes with macOS. It can't keep up with a picture that changes every frame, so both the picture and the controls lag badly. Use one of the terminals above instead. Ghostty, Kitty and WezTerm are free.

## Settings

Settings live in `~/.config/flightty`, or in `flightty` under `$XDG_CONFIG_HOME` if you have that set. `drone.conf` holds the drone you picked, `music.conf` whether the music is off and `video.conf` whether the video is analog or digital. Each radio gets a file named after it with its stick mapping. Deleting a file puts that setting back to its default.

## Development

```sh
cargo test --release
cargo clippy --release --all-targets
```

The code is split into `physics` (the drone, flight controller and rapier world), `world` (course generation and meshes), `render` (a software rasterizer, the camera and the terminal output), `ui` (menu, HUD and radio setup), `input` (keyboard, gamepads and the setup wizard) and `audio`.

The music masters are kept out of git. To change a track, put its WAV in `assets/music` as `Track N.wav` and run `scripts/encode-music.sh`, which needs `oggenc` from vorbis-tools. It writes the `NN.ogg` files the game embeds. Tracks need to be 48 kHz stereo. A new track also needs a line in `TRACKS` in `src/audio/music.rs` and the length of `TRACKS` raised by one.

Built with [ratatui](https://ratatui.rs/) and [crossterm](https://docs.rs/crossterm/) for the terminal, [nalgebra](https://nalgebra.org/) for the math, [rapier](https://rapier.rs/) for physics, [gilrs](https://gitlab.com/gilrs-project/gilrs) for gamepads, [rodio](https://docs.rs/rodio/) for audio and [rand](https://docs.rs/rand/) for course generation.

## License

The code is under the MIT license, see [LICENSE](LICENSE). The music in `assets/music` was made with Suno and is under [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/), so you can reuse it as long as you credit it. See [assets/music/LICENSE](assets/music/LICENSE).
