# Situscope

A EuroScope plugin with its own native display, aimed at members of VATCAN.
A bridge plugin inside EuroScope streams traffic to a separate scope
application that runs on Windows, macOS and Linux.

**Status: early.** Targets, data tags and the menu bar of a CSiT display are
drawn the way VATCANSitu draws them; the map and the rest of EuroScope's
window are still to come.

## Try it without EuroScope

Install [Rust](https://rustup.rs), then:

```bash
cargo run --release -p situ-app -- --demo --sector tests/fixtures/demo.sct
```

Right-drag to pan, scroll to zoom, click a target to open or close its data
tag, middle-drag a tag to move it. On Linux, first install
`libfontconfig1-dev libxkbcommon-dev libxkbcommon-x11-0`.

## Use it with EuroScope

1. Get `SituscopeBridge.dll` from the latest
   [CI run](https://github.com/Mi1h0use/situscope/actions) (or build it, below)
   and load it in EuroScope: *Other Set → Plug-ins → Load*.
2. Start the display with your own sector file:

```bash
cargo run --release -p situ-app -- --sector path/to/your.sct --asr path/to/display.asr
```

Fonts come from your system: install EuroScope (for its font) and, outside
Windows, Segoe UI, to get the real look.

To run the display on another machine (for example EuroScope in a VM), type
this in EuroScope:

```
.situ token choose-a-secret
.situ bind 0.0.0.0
```

and start the display with
`--connect <euroscope-machine>:47810 --token choose-a-secret`.

`.situ readonly on` stops displays from changing anything in EuroScope.

## Build the plugin (Windows)

Needs Visual Studio 2022 with the C++ workload.

```bash
cmake --preset win32 -S plugin
```

```bash
cmake --build plugin/build/win32 --config Release
```

The DLL is `plugin/build/win32/Release/SituscopeBridge.dll`.

## More

- `situscope --help` lists all options.
- [`docs/protocol.md`](docs/protocol.md) describes the bridge protocol.
- `cargo test --workspace` runs the tests.
- Sector files are not included and must not be committed; use your own.

Built with [Slint](https://slint.dev).
