# Rust rewrite migration tracker

Branch `rust`. The Go implementation has been removed (see the
post-parity cleanup note below); every Rust unit landed as its own
granular commit so it could be reverted independently.

Build/test after the rewrite:

- Rust: `cargo test --workspace` (live adapter tests are env-gated, e.g.
  `AXCTL_HYPRLAND_LIVE=1 cargo test -p axctl-hyprland --test live -- --nocapture`)
- Rust binary: `cargo build -p axctl` → `target/debug/axctl` (`make build` for release)

## Architecture decisions (deviations from the crate research)

- **No async runtime in the core.** The Go daemon is thread-per-connection
  with blocking compositor/D-Bus calls; the Rust core mirrors that with
  `std::thread` + `mpsc` (per-client serialized outbound queue of 256,
  dedicated writer thread). This keeps the narrow capability traits
  synchronous and shaped exactly like the Go ports. D-Bus service crates
  (notifications/tray/mpris/network/bluetooth/keyring) are expected to use
  `zbus` 6 from their own runtime threads, bridging back over channels.
- **Libraries adopted where they remove hand-rolled code:**
  `serde`/`serde_json` (wire), `toml` (config), `glob` (includes,
  Go-compatible options), `notify` 9 (config/application watching),
  `base64`, `regex` (source search), `libc` (peer credentials, signals).
  Adopted for Wayland contexts: `wayland-client` +
  `wayland-protocols(-wlr)` + `wayland-scanner` (replacing the Go
  hand-rolled clipboard wire codec and generated bindings), `zbus` 6
  for D-Bus, `png` for screenshots, `aes-gcm`/`sha2` for clipboard
  history. The network observer hand-rolls rtnetlink/nl80211 over raw
  sockets (no extra netlink crates), and the Pulse audio client is a
  port of the Go tagstruct client rather than using libpulse bindings.
- **Crate-per-context dependency rules** mirror `arch_test.go`: adapters
  depend only on `axctl-ipc`; `axctl-config` only on `axctl-ipc`;
  `axctl-ipc` on nothing; leaf services must not depend on
  `axctl-server`/`axctl-config`. Enforced by Cargo's dependency graph.

## Parity status

| Area | Status |
| --- | --- |
| Wire protocol (framing, 24 MiB cap, Go JSON escaping, float formatting, field order) | Done, byte-verified against the Go daemon (zero-bundle and live Hyprland) |
| Transport (socket path precedence, SO_PEERCRED) | Done |
| Server dispatch/gating/subscription hub | Done |
| CLI: version/usage/`-c`, generic categories + `rpc_params`, `docs`/`skill`/`source`, `media`, `clipboard`, `screenshot`, `bluetooth`, `subscribe` | Done (usage/help texts diffed byte-identical against Go) |
| Daemon: detection (Mango session tries Mango only; else Hyprland → niri → Mango), single-instance, signals, TOML load/apply/watch, generated files | Done for Hyprland (generated `.conf`/`.lua` byte-identical on the real config) |
| `axctl-ipc` domain (types, cache, capability traits, config types) | Done |
| `axctl-config` (types/paths/loader/state Plan-Commit/handler/apply/watcher) | Done |
| Compositor handlers Window/Workspace/Monitor/Layout/System/Config | Done (Config handler registered in daemon) |
| niri adapter (JSON-RPC socket, events, KDL generator) | Done (fake-socket tests; no live niri session here) |
| Services: darkmode, brightness (sysfs+DDC, live-verified), applications+icons (live-verified), keymon, mpris (zbus, live-verified), notifications (zbus server, private-bus verified), tray (zbus watcher server, private-bus verified byte-identical vs Go), bluetooth (BlueZ system-bus backend + pairing agent prompts, live-verified byte-identical vs Go on the real adapter), audio (pure-Rust native Pulse protocol client port, live-verified byte-identical snapshots vs Go on pipewire-pulse) | Done |
| Hyprland adapter (IPC, events+geometry poll, generators) | Done, live-verified |
| Mock compositor (`axctl-ipc-mock`) | Done |
| Mango adapter (mmsg socket + watches + generator; Go dwlipc bindings are unused and not ported) | Done (fake-server verified byte-identical vs Go incl. subscribe events) |
| Wayland client contexts: idle (ext-idle-notify, idle-inhibit, layer-shell overlay mapping; live-verified byte-identical vs Go on Hyprland), clipboard manager (generated ext/wlr data-control bindings replace the hand-rolled wire codec; encrypted history + Secret Service keyring; live-verified byte-identical vs Go incl. external capture via wl-copy/wl-paste), screenshot (wlr-screencopy + ext-image-copy-capture + Hyprland export via vendored XML generation; pixel-identical frames vs Go on Hyprland, PNG encoder differs) | Done |
| Services: (all done — see Services row above) | Done |
| `Service.Status` availability flags | Done (byte-identical vs Go on this machine with all services live) |
| Nix packaging (`flake.nix` Rust `buildRustPackage` with `cargoLock`, `AXCTL_VERSION` embedded; verified `nix build` + isolated binary) | Done |

## Post-parity cleanup

- The Go tree (`*.go`, `go.mod`/`go.sum`, `pkg/`, `cmd/`) has been removed
  on this branch; the Rust workspace is the only implementation. The Go
  code remains reachable in git history before this commit.

## Known intentional deviations / preserved quirks

- Unhandled method (unknown prefix) replies with **both** `"result":"ok"`
  and `"error":"method not found"`, exactly like Go.
- Initial `State.Dump` never carries `overview_open`; later broadcasts do
  when known.
- Config merge does not merge `[target]`, `appearance.layout`, or
  `animations.workspace_style` across includes (Go behavior preserved).
- `Layout.Next/Prev` returns the pre-mutation layout copy (Go behavior);
  the no-current-layout panic case is handled without panicking.
- Empty keybind/rule lists serialize as `[]` where Go emits `null` for nil
  slices in re-marshaled payloads (semantically equivalent for adapters).
- Map iteration in generated keybinds is sorted (Go map order is random).
- CLI validation errors that embed Go/serde error texts (e.g. JSON parse
  errors from `Config.Batch`) carry the Rust parser's message after the
  same prefix.
- Screenshot PNG bytes differ from Go's encoder (different filtering/
  compression); decoded pixels are identical.
- The daemon releases the process-wide stdio locks before starting
  (the Go CLI's locked stdout/stderr handles would otherwise block
  handler-thread logging in Rust).
