# Micy

A native Linux configuration app for **ATK A9-series mice**. It talks to the
mouse’s own vendor protocol over `/dev/hidraw`, so changes are applied on the
hardware and survive reboots — nothing here is simulated.

Tested against an **ATK A9 Plus NK** (`373b:1216` NearLink receiver, CID/MID
`2,26`, PAW3950DM, firmware 1.0.17). NearLink models are labelled as such even
though the dongle reports the generic “wired 1K” link code.

## Install (one line)

Copy this into a terminal:

```sh
curl -fsSL https://raw.githubusercontent.com/SONGOKU00mjk/micy/main/install.sh | bash
```

The script downloads the source, builds the release binaries with Cargo,
installs `micy` and `micyctl` into `~/.local/bin`, adds the desktop entry and
icon, and installs a udev rule when it can do so without a password prompt. It
does not need root; only the optional udev fallback may ask for `sudo`.

From a checkout, the same script works locally:

```sh
git clone https://github.com/SONGOKU00mjk/micy.git
cd micy
./install.sh
```

Remove everything again with:

```sh
./install.sh --uninstall
```

If `~/.local/bin` is not in your `PATH`, run `micy` from the app menu or use the
full path.

## What it does

- **Battery** — percentage and charging state, polled in the background.
- **DPI** — all eight stages, edited individually, sensor-grid clamping, and a
  one-click active stage. Per-stage colours are shown when the model has them.
- **Polling rate** — every rate the detected link supports.
- **Buttons** — remap the five main buttons plus the bottom button to:
  mouse buttons, DPI cycle/up/down, scrolling, profiles, or any keyboard key
  with Ctrl/Shift/Alt/Win modifiers. Writes are read back and verified.
- **Performance** — lift-off distance, debounce, sleep timeout, motion sync,
  ripple control, angle snapping, sensor mode.
- **Device** — model, CID/MID, sensor, firmware, link type, node path.
- **Light** — the window is rasterized on the CPU, so Micy uses roughly 40 MB
  of memory, starts quickly, and never loads a GPU driver.

The app is deliberately honest about hardware limits: features the model does
not expose (per-stage RGB, far-distance mode, Competitive Max) are shown as
unsupported instead of being faked.

## Command line

`micyctl` is built on the same core and is useful for scripts and quick checks:

```sh
micyctl list
micyctl info
micyctl battery
micyctl set dpi 1 1600
micyctl set active 1
micyctl set polling 1000
micyctl set lift 1.0
micyctl set debounce 4
micyctl set sensor competitive
micyctl set button 4 key:4          # Forward -> A
micyctl set button 4 default
micyctl set button 5 dpi-cycle
```

`micyctl help` lists every field and action.

## Build from source

You only need this section if you are developing Micy; the installer does it for
you.

```sh
cargo run --release                  # builds and starts the GUI
cargo build --release --workspace
cargo test -p micy-core
```

Binaries:

- `target/release/micy` — the desktop app.
- `target/release/micyctl` — the CLI.

## Permissions

Micy needs read/write access to the mouse’s hidraw node. Most desktop setups
already grant this through a udev rule; if `micyctl list` shows the device as
`locked`, run:

```sh
sudo install -m 0644 packaging/99-micy-mouse.rules /etc/udev/rules.d/
sudo udevadm control --reload-rules && sudo udevadm trigger
# then replug the receiver
```

If your distribution does not tag hidraw nodes with `uaccess`, replace the
`TAG+="uaccess"` line with an explicit group such as `GROUP="input"` and add
yourself to that group.

## Sleeping mice

Wireless mice stop answering configuration requests after their idle timeout
(30 s by default). The app detects this, shows a “waiting for the mouse” page,
and re-checks every few seconds so it reconnects as soon as the mouse is moved.
Clicking a button on the mouse wakes it too.

Some receivers answer the battery command from a cache while the mouse is
asleep. The wake probe therefore asks for the **configuration block**, which
only the mouse itself can produce.

## Layout

```
crates/micy-core   protocol codec, model table, HID discovery, device I/O
crates/micy-render CPU rasterizer for egui (vendored, MIT OR Apache-2.0)
crates/micyctl     scriptable command-line client
crates/micy        egui desktop application and winit/softbuffer runner
packaging          udev rule, desktop entry and icon
docs/PROTOCOL.md   the wire protocol, as verified on hardware
install.sh         the installer used by the one-liner above
```

## Verification

`cargo test -p micy-core` runs the protocol tests against captures from the real
receiver. On hardware, the following were exercised and read back:

- battery / charging;
- DPI stage write (`SetDpi`) and re-read;
- keyboard remap (`Ctrl+A` on Forward), read back, then restored;
- mouse remap, read back, then restored;
- every performance setting (polling, lift-off, debounce, sleep, motion sync,
  ripple, angle snapping, sensor mode), each restored afterwards.

## Notes

- This is not the older ATK 16-byte EEPROM protocol on usage page `0xff02`.
  It is the newer “BITMOUSE” protocol on usage page `0xff05`, report id `0x08`.
- Only the vendor configuration interface is opened. The mouse keeps working
  normally while the app is open.
- The app never requires root.
- The protocol is documented in [`docs/PROTOCOL.md`](docs/PROTOCOL.md).

## License

Micy is free software, licensed under the **GNU General Public License v3.0 or
later**. See [`LICENSE`](LICENSE) for the full text.

The CPU rasterizer in `crates/micy-render` is vendored from
`egui_software_backend` by DGriffin91 and remains dual-licensed MIT OR
Apache-2.0; see that directory for the license files and attribution.
