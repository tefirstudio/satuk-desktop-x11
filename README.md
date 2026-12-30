# Satuk X11 Window Manager

[![Checks](https://github.com/tefirstudio/satuk-desktop-x11/actions/workflows/check.yml/badge.svg)](https://github.com/tefirstudio/satuk-desktop-x11/actions/workflows/check.yml)

Independent native X11 window manager for Satuk Desktop using x11rb.

**Stage** · A native X11 window manager runs on an independent X server: selection ownership, EWMH root and client properties, RandR outputs, ICCCM client management, hybrid master-stack tiling, passive key grabs, dialogs, struts and dock panels are implemented and verified against Xvfb with `cargo test`. Not implemented yet: compositing, XKB group switching, XDND, frame decorations, restart while clients exist and the IPC transport.

The binary is `satuk-x11`, the library target is `satukx11`. It reuses the shared policy library `satuk-desktop-core` for every window decision: X events are translated into `satuk::event::Event` values, every `satuk::effect::Effect` is executed against the X server, and no layout policy lives in this repository.

## Start here

Run `bash scripts/check.sh` at the repository root. It checks project structure, formatting, lint, tests and a locked release build. The integration tests start their own `Xvfb` displays at or above `:200`, inject keys through the `XTEST` extension and stop every server they started.

Configuration is read from `--config <path>` or `$XDG_CONFIG_HOME/satuk-desktop/desktop.toml`. While the core configuration parser is still in development, every rejected or missing file falls back to `Config::default()` with a rendered, localised diagnostic on stderr.

Startup and shutdown print JSON lines on stderr with monotonic timestamps. Startup errors such as "another window manager is running" are localised from the Turkish and English catalogs in `locales/`, selected from `LC_ALL`, `LC_MESSAGES`, `LANG` and `LANGUAGE` with English fallback.

See the [implementation notes and acceptance status](ACCEPTANCE.md) for the supported atoms, the key translation and repeat policy, the unmap counting, the configure request policy and the EWMH feature list.

## Community

[Contributing](CONTRIBUTING.md) · [Conduct](CODE_OF_CONDUCT.md) · [Security](SECURITY.md) · [Issues](https://github.com/tefirstudio/satuk-desktop-x11/issues)

License pending. No open source license has been granted.
