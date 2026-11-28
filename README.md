# Situscope

A EuroScope plugin with its own native display, aimed at members of VATCAN.
A bridge plugin inside EuroScope streams traffic to a separate scope
application that runs on Windows, macOS and Linux.

**Status: early and read-only.** You can look, pan and zoom; the look is a
placeholder.

## Try it without EuroScope

Install [Rust](https://rustup.rs), then:

```bash
cargo run --release -p situ-app -- --demo --sector tests/fixtures/demo.sct
```

Drag to pan, scroll to zoom. On Linux, first install
`libfontconfig1-dev libxkbcommon-dev libxkbcommon-x11-0`.

## Use it with EuroScope

1. Build the plugin (below) and load `SituscopeBridge.dll` in EuroScope:
   *Other Set → Plug-ins → Load*.
2. Start the display with your own sector file:

```bash
cargo run --release -p situ-app -- --sector path/to/your.sct
```

To run the display on another machine (for example EuroScope in a VM), type
this in EuroScope:

```
.situ token choose-a-secret
.situ bind 0.0.0.0
```

and start the display with
`--connect <euroscope-machine>:47810 --token choose-a-secret`.

## Build the plugin (Windows)

Needs Visual Studio 2022 with the C++ workload, and the EuroScope SDK files
described in [`plugin/third_party/euroscope`](plugin/third_party/euroscope/README.md).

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
