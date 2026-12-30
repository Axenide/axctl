---
name: axctl
description: Use axctl to inspect or manage windows, workspaces, and monitors on Hyprland, niri, or Mango, or to integrate with its local IPC and desktop services.
---

<!-- agent-only page: lives outside the docs wiki tree on purpose -->

# Use axctl

This page is the agent guide: meta-instructions telling an agent how to
discover and read the bundled documentation and source snapshot. It is not
reference material itself — the reference pages linked from the
[documentation index](../../docs/README.md) are the content, written for both
humans and agents.

Read the documentation for the installed version before choosing a command:

```sh
axctl docs --help
axctl docs cli
axctl docs find "feature not supported"
```

`axctl docs` opens the index and `axctl docs skill` returns this guide. These
commands work without the daemon. In a checkout, see `docs/README.md`.

When the documentation is not enough, inspect the source snapshot built into
the same binary:

```sh
axctl source list crates/axctl-server
axctl source search 'UnixListener' crates/axctl-server
axctl source read crates/axctl-server/src/server.rs:1:80
```

Source paths are relative, slash-separated paths inside that snapshot. Do not
use absolute paths, backslashes, or `..` segments. Listing and search results
are capped; truncation and skipped-file notices go to stderr.

## Inspect first

Run read-only commands to discover current IDs and state before making changes:

```sh
axctl system get-compositor
axctl window list
axctl workspace list
axctl monitor list
axctl media list
axctl network status
axctl network devices
axctl audio status
axctl audio devices
axctl bluetooth status
axctl bluetooth adapters
```

Treat window and workspace IDs as opaque strings, even if they look numeric.
Use IDs returned by the current session, and pass an explicit target when an
action would otherwise use the active window. Check `axctl docs compositors`
before relying on the same action across backends; unsupported operations and
toggle-only behavior are not interchangeable.

For MPRIS players, use `axctl media info --all` for identity and capabilities,
`axctl media metadata --all` for track metadata, and `--player NAME` to target
a control. For an integration, subscribe before querying initial state.
See `axctl docs cli`, `axctl docs ipc-api`, and `axctl docs events`.

For networking, start with `axctl network status` and `axctl network devices`.
The service is backend-agnostic: it observes via netlink and controls each
device only through its current owner (NetworkManager first, then iwd,
wpa_supplicant, systemd-networkd, rfkill), never two managers at once.
Subscribe before querying initial network state, as with media. See
`axctl docs services` ("Network") before connecting, forgetting, toggling
radios, or starting a hotspot: permissions follow the owner's Polkit/D-Bus
policy, saved profiles need no password, and an iwd passphrase for a *new*
secured network is currently unsupported (no secret agent yet).

For audio, start with `axctl audio status` and `axctl audio devices`.
Devices are addressed by server name (for example a `bluez_output.…` or
`alsa_output.…` sink); stream indices are ephemeral, so list streams
immediately before addressing one. One native Pulse-protocol backend
covers PulseAudio and PipeWire's `pipewire-pulse`; subscribe before
querying initial state, as with media/network. See `axctl docs services`
("Audio") for volume semantics, monitor sources, card profiles, and the
`pipewire-pulse` suspend limitation.

For Bluetooth, start with `axctl bluetooth status` and
`axctl bluetooth adapters` (then `devices`/`scan` once an adapter is
chosen). BlueZ over the system D-Bus is the sole backend and is detected
passively — no BlueZ means status `unavailable`, which is not a daemon
failure. Address adapters/devices explicitly: with more than one adapter,
never guess, and pass the `hciN`/`<adapter>/<MAC>` the listing returned.
Pair interactively with `axctl bluetooth pair <ADDR>` (it subscribes,
polls `PairingPending`, and prompts on stdin); programmatically, subscribe
first, call `Pair` on a separate connection (it blocks), answer
`Event.BluetoothPairingPrompt` via `Bluetooth.PairingReply`, and re-query
`PairingPending`/`Adapters`/`Devices` to resync (prompts are not replayed,
expire after 3 minutes). See `axctl docs services` ("Bluetooth") for agent
capabilities, PIN/passkey prompt kinds, and out-of-scope limits (GATT
server/advertising, custom profiles).

For notifications, start with `axctl notification status`. `list` returns the
persistent history and still includes active notifications; transient ones
never appear in it. Use the IDs from a current `list`/`active` for `dismiss`,
`close`, `delete`, `pause`, `resume`, or `action` — unknown IDs are errors.
There is no CLI verb to create a notification: use `notify-send` (D-Bus) or
IPC `Notification.Send`. Subscribe before querying initial state for live
received/action/closed events. History is encrypted at rest with a Secret
Service key when a keyring is available; if `notification status` reports
`persistence: degraded`, history is memory-only (unlock the keyring and
restart the daemon to load the persisted history). See `axctl docs services`
("D-Bus notifications") for expiry, close reasons, persistence/corruption
recovery, and the at-rest security model.

For the clipboard, start with `axctl clipboard status`. `copy` reads stdin,
`paste` writes raw bytes, and `history` only lists metadata. Read
`axctl docs configuration` before enabling this service or its optional
encrypted history. Clipboard operations can alter or expose user data. For screenshots, use `axctl screenshot capture` to write a PNG to the pictures directory by default, or `--output -` for raw PNG bytes on stdout (see `axctl docs cli`).

If the CLI cannot connect, check whether the daemon is running and whether both
processes use the same socket. The order is `AXCTL_SOCKET`,
`$XDG_RUNTIME_DIR/axctl.sock`, then `/tmp/axctl-<uid>.sock`. If you need to start
the daemon, run `axctl daemon` as the session user and keep it running. If
compositor-dependent commands still fail, check the detected compositor and
session environment in `axctl docs architecture`.

## Build an integration

- Use the CLI for one-off queries and actions. For a programmatic integration,
  read `axctl docs ipc-api` and connect to axctl's Unix socket, not the
  compositor's native socket.
- Send one newline-terminated JSON object per request with an `id`, an exact
  method name such as `Window.List`, and a `params` object. Check the response
  for `error` before consuming `result`. Do not rely only on the CLI exit
  status to detect a failed IPC operation.
- For live state, use `axctl subscribe` or send `System.Subscribe` over a
  dedicated IPC connection. The initial `State.Dump` is followed by events.
  Not every event carries a state snapshot. See `axctl docs events`.
- Before changing configuration, read `axctl docs configuration`. Distinguish
  runtime settings from operations that generate files and reload the
  compositor. For service availability, consult `Service.Status` in
  `axctl docs ipc-api`.
