# axctl documentation

This documentation describes axctl's implemented behavior: the daemon, CLI,
local protocol, data model, configuration, and supporting services.
Compositor-specific behavior is called out explicitly; the same command does
not necessarily have identical semantics across all backends.

These pages are also bundled in the axctl binary and can be read offline;
the [CLI reference](cli.md) documents the bundled-reader commands.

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
- [Events and state](events.md): cache/event model and service events.
- [JSON data schema](wayland_schema.json): structural schema for shared state
  objects.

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
only (this index is the landing page) — no links out of the directory except
to the JSON schema file.

To publish it, point any static site generator that renders a Markdown
folder at this directory (for example MkDocs with this directory as its
source/docs directory, or GitHub Pages). For a GitHub Wiki instead, copy
these pages into the repository's `.wiki` repository, renaming `README.md`
to `Home.md`; the relative page links then resolve between wiki pages. No
hosting is wired up yet. The agent guide is not part of this tree at all: it
lives with the binary crate at `crates/axctl/SKILL.md` and is served by
`axctl skill`, so nothing here needs excluding when publishing.
