# axctl documentation

This documentation describes axctl's implemented behavior: the daemon, CLI,
local protocol, data model, configuration, and supporting services.
Compositor-specific behavior is called out explicitly; the same command does
not necessarily have identical semantics across all backends.

## Browse from the command line

The executable includes this index, the Markdown topics below, the agent
guide, and a curated snapshot of the public source tree. No checkout, network
connection, or running daemon is needed.

```sh
axctl docs --help
axctl docs cli
axctl docs configuration
axctl docs find "Unix socket"
axctl skill
axctl source list crates/axctl-server
axctl source search 'UnixListener' crates/axctl-server
axctl source read crates/axctl-server/src/server.rs:1:80
```

Use the page's filename without `.md` as its topic name. The index is `index`
(`axctl docs` is shorthand for `axctl docs index`), and the agent guide is
`skill` (`axctl docs skill` also prints it). Search ignores case and reports
matching lines as `topic:line: text`.

`axctl source` reads only the snapshot compiled into the installed binary. It
lists and recursively searches bundled directories and reads one regular file
or an inclusive 1-based line range. Paths must be relative and slash-separated;
absolute paths, backslashes, and `..` segments are rejected.

## Contents

- [Architecture and lifecycle](architecture.md): compositor detection, socket,
  security, cache, and request flow.
- [CLI reference](cli.md): available commands, arguments, and examples.
- [IPC API](ipc-api.md): message format, methods, parameters, and events.
- [TOML configuration](configuration.md): configuration files, imports, rules,
  keybinds, and per-compositor config generation.
- [Data model](data-model.md): windows, workspaces, monitors, layouts, and
  normalized identifiers.
- [Backends](compositors.md): differences and unsupported operations in
  Hyprland, niri, and Mango.
- [System services](services.md): applications, icons, notifications, tray,
  MPRIS media players, clipboard, brightness, idle, dark mode, and modifier-alone binds.
  Bluetooth control (adapters, discovery, pairing agent, devices) is the
  [Bluetooth section of System services](services.md#bluetooth).
- [Agent guide](../SKILL.md): practical workflows and integration checks.
- [JSON data schema](wayland_schema.json): structural schema for shared state
  objects; available in the repository, not bundled in the CLI.

## Quick start

```sh
axctl daemon
axctl window list
axctl workspace active
axctl subscribe
```

The daemon must remain running during normal use. Most CLI commands are daemon
clients; they do not connect directly to the compositor's IPC socket.

## Scope

axctl provides a common layer for Hyprland, niri, and Mango, along with local
services that do not depend on a compositor. The common layer does not hide
differences that lack a direct equivalent: some methods return `feature not
supported`, some lists use static introspection, and some operations are blind
toggles on a backend. Check [Backends](compositors.md) before relying on an
operation in portable scripts.
