# Satuk X11 Window Manager

[![Checks](https://github.com/tefirstudio/satuk-desktop-x11/actions/workflows/check.yml/badge.svg)](https://github.com/tefirstudio/satuk-desktop-x11/actions/workflows/check.yml)

Independent native X11 window manager for Satuk Desktop using x11rb.

**Stage** · Design and acceptance criteria. This repository has no runnable desktop component or published release yet.

Deliver a real X11 window manager in Rust using x11rb on an independent Xorg server. This session must function with no parent Wayland compositor and no XWayland. Reuse core window policy.

## Start here

Read the [implementation scope and acceptance cases](ACCEPTANCE.md) and [desktop architecture](https://github.com/tefirstudio/satuk-desktop). Run `bash scripts/check.sh` at the repository root. It checks project structure today. It enforces formatting, lint, tests and release builds once a Rust manifest exists.

Changes belong in this repository. The [integrated source tree](https://github.com/tefirstudio/satuk-desktop/tree/main/components/x11) tracks the verified main revision.

## Community

[Contributing](CONTRIBUTING.md) · [Conduct](CODE_OF_CONDUCT.md) · [Security](SECURITY.md) · [Issues](https://github.com/tefirstudio/satuk-desktop-x11/issues)

License pending. No open source license has been granted.
