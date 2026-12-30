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
- [Agent guide](skill.md): for AI agents — how to discover and use
  `axctl docs`/`axctl source`. (The pages above are the reference content,
  written for both humans and agents.)
- [Events and state](events.md): cache/event model and service events.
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

## Hosting this documentation as a wiki

This directory is a self-contained wiki tree: plain Markdown pages, each
starting with a single `#` heading, linked to each other with relative links
only (this index is the landing page). It is also the exact tree embedded in
the `axctl` binary for offline reading, so keep pages self-contained when
editing — no links out of the directory except to the JSON schema file.

To publish it for humans, point any static site generator that renders a
Markdown folder at this directory (for example MkDocs with this directory as
its source/docs directory, or GitHub Pages). For a GitHub Wiki instead, copy
these pages into the repository's `.wiki` repository, renaming `README.md`
to `Home.md`; the relative page links then resolve between wiki pages. No
hosting is wired up yet — when it is, keep the links relative and list new
pages in the contents above so both the CLI topics and the wiki stay in sync.
