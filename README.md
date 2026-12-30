# Satuk X11 Window Manager

[![Checks](https://github.com/tefirstudio/satuk-desktop-x11/actions/workflows/check.yml/badge.svg)](https://github.com/tefirstudio/satuk-desktop-x11/actions/workflows/check.yml)

Independent native X11 window manager for Satuk Desktop using x11rb.

**Stage** · A native X11 window manager runs on an independent X server: selection ownership, EWMH root and client properties, RandR outputs, ICCCM client management, hybrid master-stack tiling, passive key grabs, dialogs, struts and dock panels (including docks whose type only arrives after mapping, which are adopted without ever being tiled or focused) and the IPC control socket are implemented and verified against Xvfb with `cargo test`. Not implemented yet: compositing, XKB group switching, XDND, frame decorations and restart while clients exist.

The binary is `satuk-x11`, the library target is `satukx11`. It reuses the shared policy library `satuk-desktop-core` for every window decision: X events are translated into `satuk::event::Event` values, every `satuk::effect::Effect` is executed against the X server, and no layout policy lives in this repository.

## Start here

Run `bash scripts/check.sh` at the repository root. It checks project structure, formatting, lint, tests and a locked release build. The integration tests start their own `Xvfb` displays at or above `:200`, inject keys through the `XTEST` extension and stop every server they started.

Configuration is read from `--config <path>` or `$XDG_CONFIG_HOME/satuk-desktop/desktop.toml`. Every rejected or missing file falls back to `Config::default()` with a rendered, localised diagnostic on stderr.

Startup and shutdown print JSON lines on stderr with monotonic timestamps. Startup errors such as "another window manager is running" are localised from the Turkish and English catalogs in `locales/`, selected from `LC_ALL`, `LC_MESSAGES`, `LANG` and `LANGUAGE` with English fallback.

See the [implementation notes and acceptance status](ACCEPTANCE.md) for the supported atoms, the key translation and repeat policy, the unmap counting, the configure request policy, the EWMH feature list and the IPC details.

## IPC control socket

The session manager exports `SATUK_SOCKET` (the full socket path) and `SATUK_NAMESPACE` to this window manager. When `SATUK_SOCKET` is set the manager serves the control socket there; otherwise the path is derived as `$XDG_RUNTIME_DIR/satuk-desktop/x11-<display>.sock`, or `$XDG_RUNTIME_DIR/satuk-desktop/<namespace>.sock` when `SATUK_NAMESPACE` is set, so `satuk-x11` also runs standalone. The socket file is created with mode 0600 inside a 0700 directory, only peers with the same uid are accepted and frames are newline-delimited JSON with a 64 KiB message limit.

All sixteen protocol commands are served from the same `satuk::desktop::Desktop` state the X events drive: `Ping`, `Version`, `Inspect`, `Windows`, `Workspaces`, `Outputs`, `Focus`, `Bindings`, `Config` and `ConfigValidate` report state, while `Execute`, `Window`, `ConfigReload`, `ConfigReset` and `ConfigRollback` apply through the core reducer and their effects are executed against the X server exactly like key-driven actions. Every effect batch is broadcast to peers that sent `Subscribe`, as `Effects` notices; a subscriber that stops reading is dropped with a `Closed` notice once its outgoing queue passes the backpressure limit. `ConfigReload` without a file applies `$XDG_CONFIG_HOME/satuk-desktop/desktop.toml` through the reducer candidate path, so a rejected candidate changes nothing and its diagnostics are returned to the requester.

If another live session already serves the derived or exported path, the bind fails with `Busy`, the manager logs a localised diagnostic and keeps running without IPC instead of aborting the desktop. The socket file is removed when the manager shuts down.

Clients talk to the socket with `satuk-core` (`satuk-core windows`, `satuk-core focus`, `satuk-core exec workspace.2`, `satuk-core window <id> close`, `satuk-core config reload`, `satuk-core subscribe`) or the `satuk::ipc::Client` API. `tests/acceptance.rs` drives the full flow on Xvfb, including a run of the real `satuk-demo` client when `SATUK_DEMO_BIN` points at a built demo binary.

## Community

[Contributing](CONTRIBUTING.md) · [Conduct](CODE_OF_CONDUCT.md) · [Security](SECURITY.md) · [Issues](https://github.com/tefirstudio/satuk-desktop-x11/issues)

License pending. No open source license has been granted.
