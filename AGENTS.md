# axctl agent guide

Axctl is a single Go binary (module `axctl`, Go 1.27.1+) with daemon and CLI roles. The entrypoint is root `main.go`, not `cmd/`.

## Commands

- Build: `go build -o axctl .` (`make build` is the same). Avoid `make install` unless explicitly installing: it sudo-installs to `/usr/local/bin/axctl`, deletes the local binary, and adds the target user to the `video`/`i2c` groups brightness needs (same in `install.sh`).
- Focused tests:
  - Root CLI/docs/source: `go test . -run 'TestSourceCommands|TestDocsCommands' -count=1 -v`
  - One package/test: `go test ./pkg/ipc/niri -run '^TestListWindowsParsing$' -count=1`
- Full tests: `dbus-run-session -- go test -count=1 ./...`
  - Prefer this over bare `go test ./...`: tray/watcher tests need an isolated session bus; on the ambient user bus they can time out acquiring the StatusNotifierWatcher name.
- Format changed Go files with `gofmt -w <files>`. No lint/typecheck config or task is defined in this repo; do not invent one without checking first.
- Release-style check: `CGO_ENABLED=0 GOOS=linux GOARCH=amd64 go build -o /tmp/opencode/axctl .`, then run the artifact from an empty temp directory when changing embeds, `docs`, `skill`, or `source`.
- Mango live tests are opt-in and session-mutating: `AXCTL_MANGO_LIVE=1 go test ./pkg/ipc/mango -run '^TestMangoLive' -count=1`. Run only in a real Mango session; they query the session, toggle overview/layout state temporarily, and restore it.
- Nix: `nix build`. `flake.nix` pins `vendorHash` and the `main.Version` ldflag; dependency changes commonly require updating `vendorHash` after a Nix build error.
- There is no test CI workflow. `.github/workflows/release.yml` only builds release assets on `v*` tags.

## Architecture guardrails

### Maintain the DDD/SOLID architecture

This codebase is deliberately structured as bounded contexts behind narrow capability ports. Keep it that way in every change; do not reintroduce coupling for convenience:

- **Contexts own their rules in their own packages** (`pkg/ipc` adapters, `pkg/config`, `pkg/idle`, `pkg/brightness`, `pkg/darkmode`, `pkg/applications`, `pkg/notifications`, `pkg/tray`, `pkg/clipboard`, `pkg/mpris`, `pkg/keymon`, `pkg/icons`, `pkg/network`, `pkg/audio`, `pkg/transport`). `pkg/server` is transport + application coordination only: per-category handlers behind `dispatchRequest`, no business rules that belong to a context, no concrete compositor adapters, no direct Wayland/exec system logic.
- **Respect the dependency rules** enforced by `arch_test.go` fitness tests: adapters import only `pkg/ipc` (plus generated Wayland packages); `pkg/config` imports only `pkg/ipc` from axctl; `pkg/server` never imports compositor adapters; leaf services never import `pkg/server`/`pkg/config`. Composition (concrete wiring) belongs in `main.go` / constructors, injected via capability interfaces (`ipc.Bundle` fields, service backend interfaces, `server.Options`).
- **Consumers depend on the narrowest capability they use** (a single `ipc.*Manager`, a service backend interface), never on a concrete adapter or a fat contract. Unsupported operations must return `ipc.ErrNotSupported` honestly; never fake success. Conditional support (backend version, config key, layout) is runtime semantics — keep it behind capabilities/`GetCapabilities`, not type switches on concrete backend types outside the composition root.
- **Events and state stay typed**: adapters fill typed `ipc.Event` fields (no raw payload bag) and typed `Window`/`Workspace`/`Monitor` fields are canonical — universal data must not be duplicated into `metadata` again. `Metadata` is only for backend-specific extension data with no universal field.
- **Audio is native Pulse-protocol, single-backend:** `pkg/audio` owns axctl's own PulseAudio native-protocol client (pure Go, no cgo, no `pactl`/`wpctl` subprocess as the primary path) speaking to PulseAudio or PipeWire's `pipewire-pulse` over the session socket with cookie auth; the `pulse` backend is the sole writer of the whole audio graph. WirePlumber has no D-Bus control API — never invent one, and never drive PipeWire natively or through a second stack alongside Pulse. Device identity is the stable server name; stream indices are ephemeral handles refreshed from each snapshot. Report honestly: suspend/resume is unsupported under `pipewire-pulse` (server-side no-op), monitor sources are flagged not hidden, and with no Pulse socket the service is `ErrUnavailable`, never faked. `Audio.*` stays out of `compositorPrefixes` and `State.Dump`, events are standalone (`Event.Audio*`), and probing must stay passive (socket exists first; the pure-Go client never auto-spawns a server).
- **Brightness is native-first and coalescing:** `pkg/brightness.Service` owns the sysfs (`/sys/class/backlight`) and DDC/CI (`/dev/i2c-*`, VCP `0x10`) adapters, the enumeration/DDC-read caches, and per-device write coalescing — an idle write applies synchronously with its real error, rapid writes collapse to the latest pending value, and `Brightness.Flush` forces a pending value and returns its real result. `brightnessctl`/`ddcutil` are optional per-operation fallbacks consulted only after a native failure; they must never become required or primary, and the context must keep working with an empty `PATH`. The server handler stays a thin translator; `Event.BrightnessChanged` originates in the service through the `OnChange` callback wired in `NewWithOptions`.
- **Network is observer-universal, single-writer per device:** `pkg/network.Service` owns the backend arbitration — the rtnetlink/nl80211 observer (`netlink` backend, read-only for an unprivileged daemon) always provides devices/routes regardless of any manager, while control goes only through the backend that owns the device (NetworkManager > iwd > wpa_supplicant > systemd-networkd > rfkill, per plane overrides in `[network]`/`AXCTL_NETWORK_*_BACKEND` never override ownership). Never drive two managers against one device (e.g. do not talk to iwd/wpa_supplicant under a NetworkManager-managed interface, or to ModemManager/BlueZ while NetworkManager owns the modem/adapter), never assume root/`CAP_NET_ADMIN`/sudo/pkexec (raw nl80211 cannot join WPA networks; wpa_supplicant is layer 2 only), and return `ErrUnsupported`/`ErrUnavailable` honestly instead of faking success — including iwd passphrase provisioning for new secured networks until a secret agent exists. Wi-Fi passwords travel only to the owning backend over D-Bus/control socket, never via CLI argv and never stored. `Network.*` stays out of `compositorPrefixes` and `State.Dump`, events are standalone (`Event.Network*`), and backends are detected passively (`GetNameOwner` with `FlagNoAutoStart`) — probing must not auto-start daemons.
- **Protect invariants on every write path**: config mutations go through `Plan*` → apply/write → `Commit` (`pkg/config/state.go`, serialized by `Server.applyMu`); a rejected mutation must not change cached config or keymon projection. `StateCache` owns its slices (copies in/out). When adding a mutation path, check the rejection case, not just success.
- **Verify before merging structural changes**: run `go test . -run 'TestArchitecture' -count=1` plus the affected package tests (full suite: `dbus-run-session -- go test -count=1 ./...`). If a change seems to require breaking these rules, stop and redesign around a port/adapter or an explicit, documented exception — do not silently erode the boundaries. Intentional exceptions must be recorded here with their reason and removal condition.

- `main.go` dispatches `docs`, `skill`, and `source` before daemon/socket/config handling. `-c` is only parsed before `daemon`.
- Normal CLI categories become JSON-RPC `Category.Action` requests to axctl's own Unix socket. Do not make the CLI talk directly to a compositor socket; adapters own native transports.
- Daemon compositor detection: a Mango session (`MANGO_INSTANCE_SIGNATURE` set or `XDG_CURRENT_DESKTOP` contains `mango`) tries Mango only. Otherwise detection order is Hyprland, then niri, then Mango. If none is found, the daemon still starts independent services with a zero `ipc.Bundle`.
- Axctl socket precedence: `$AXCTL_SOCKET`, then `$XDG_RUNTIME_DIR/axctl.sock`, then `/tmp/axctl-<uid>.sock`. Daemon and CLI resolve it via `pkg/transport.DefaultSocketPath`; use `AXCTL_SOCKET` to isolate test daemons. On Linux the server verifies `SO_PEERCRED` (via `pkg/transport.VerifyPeerUID`) and accepts only the daemon UID.
- Backend contracts are the narrow capability interfaces in `pkg/ipc/interface.go` (`WindowManager`, `WorkspaceManager`, `MonitorManager`, `LayoutManager`, `ConfigManager`, `SystemManager`, `EventSource`, `CapabilityProvider`), assembled per instance into `ipc.Bundle` via `ipc.BundleOf`; there is no unified `Compositor` interface. Adapters may also implement `ipc.BackendDescriptor` (`BackendName`/`ConfigGenerators`). Keep compositor-specific types inside their adapter packages, normalize IDs to opaque strings, and map native events to the typed fields of `ipc.Event` — there is no raw payload bag; the server builds canonical wire params from typed fields.
- Unsupported backend operations must return `ipc.ErrNotSupported` (`feature not supported on this compositor`); do not fake success or invent equivalent semantics. Check `docs/compositors.md` for blind toggles, static introspection, and other non-equivalences.
- `Window.List`, `Workspace.List`, and `Monitor.List` are cache-backed; `Window.Active`/`Workspace.Active` query the backend live. Broadcast state is a cache snapshot, not an atomic compositor snapshot, and can be stale after failed queries—re-query lists for current state.
- `System.Subscribe` owns its connection after sending `State.Dump`. Preserve the per-client serialized outbound queue in `pkg/server/subscription.go` (`eventHub`); direct concurrent writes can reorder fresh and stale state.
- `pkg/server.Server` coordinates services in their own packages (`applications`, `icons`, `notifications`, `tray`, `keymon`, `idle`, `brightness`, `darkmode`) through narrow backend interfaces, plus the compositor `ipc.Bundle`. Compositor-independent methods can work when no compositor was detected (zero bundle); compositor-dependent methods are gated by `methodRequiresCompositor` in `pkg/server/dispatch.go`, which shares its route catalog with the dispatcher. Request dispatch lives in per-category handlers (`pkg/server/<category>.go`) behind `dispatchRequest`.

## Config and generated output

- Default TOML path: `$XDG_CONFIG_HOME/axctl/config.toml` or `~/.config/axctl/config.toml` if present, otherwise `~/.local/share/ambxst/axctl.toml`.
- Config `include` patterns resolve relative to the importing file; the main file overrides includes, while array fields such as keybinds/rules append during merge. The watcher watches the main file and its existing imports.
- Generated compositor config defaults live under the XDG config dir via `pkg/config/paths.go` (render/write/reload orchestration in `pkg/config/handler.go`, cached-state aggregate in `pkg/config/state.go`). `[target]` values expand `~`, pass absolute paths through, and resolve relative paths against the TOML directory. Hyprland targets intentionally split into sibling `.conf` and `.lua` outputs.
- A missing TOML file is valid: startup skips initial generation/application rather than creating one.

## Embedded docs and source

- One `bundledFS` in `source_commands.go` backs both `docs`/`skill` and `axctl source`. Its `//go:embed` whitelist is explicit: root public files and `*.go`, `docs/*`, selected `pkg/...` directories/files. Adding a new package directory or asset type may require updating the embed list or `axctl source` will silently omit it.
- All `AGENTS.md` files are intentionally excluded from the embedded snapshot, as are `assets/*.png`, `.github`, and `.git`.
- Docs topics are derived only from `docs/*.md`; `README.md` becomes `index`, and `docs/wayland_schema.json` is source-only, not a docs topic. Avoid `find`/`skill` topic collisions.
- Root docs/source tests compare bundled output with canonical checkout files, but embed changes still need the isolated built-artifact check above.

## Generated code and delicate areas

- Do not hand-edit files beginning `Generated by go-wayland-scanner`: `pkg/ipc/wayland/client/client.go`, `pkg/ipc/wayland/ext_idle_notify_v1`, `pkg/ipc/wayland/idle_inhibit_v1`, `pkg/ipc/wayland/layershell`, and `pkg/ipc/mango/dwlipc/dwl_ipc.go`.
- The only in-repo `//go:generate` directive is in `pkg/ipc/wayland/client/doc.go` for the core Wayland client. Other generated bindings have no directive; change their XML/generator source first, then regenerate.
- In `pkg/idle/monitors.go`, set Wayland idle/resumed handlers while holding `wlMu`, before unlocking; the background dispatcher can deliver events immediately.

## Documentation expectations

- User-facing docs are in English and describe implemented behavior, not changelogs. When changing CLI, IPC, config, services, or backend behavior, update the relevant pages in `docs/` (`cli.md`, `ipc-api.md`, `architecture.md`, `compositors.md`, `configuration.md`, `services.md`, index) and `SKILL.md` when agent workflow or command discoverability changes.
- Update `docs/wayland_schema.json` when shared JSON data models change.
- Package-local instruction files exist at `pkg/ipc/AGENTS.md` and `pkg/ipc/wayland/AGENTS.md`; read them for work in those trees, but executable code/config in this file wins on conflict.
