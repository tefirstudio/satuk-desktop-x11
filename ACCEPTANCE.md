## Purpose

Deliver a real X11 window manager in Rust using x11rb on an independent Xorg server. This session must function with no parent Wayland compositor and no XWayland. Reuse core window policy.

## Implementation

1. Start with Xvfb or Xephyr in isolation. Detect another WM and exit clearly without displacing it. Claim WM selection and substructure events correctly, then adopt already-mapped clients. Provide a separate Xorg session for full verification.
2. Support ICCCM protocols and EWMH, client lists, work areas, active window, desktops, window types, struts, normal hints, urgency, transient dialogs, fullscreen, stacking, close requests and focus timestamps. Honor override-redirect and desktop panels. Document supported atoms.
3. Convert X events to the same reducer events as Wayland. Handle XKB groups, compose input, modifier changes and repeat without generating duplicate events. Respect pointer grabs, keyboard navigation, standard selections and XDND. Use RandR for output changes.
4. Start with a usable non-composited mode. Keep visual compositing optional. If added, use damage tracking and XComposite behind capability checks. Avoid owning a second compositor selection. Allow a low-overhead fallback with square corners and solid surfaces.
5. Preserve native X11 behavior when communicating with shell, portal and session services. Clearly document the different isolation guarantees and any unavailable Wayland-only features.

## Acceptance

- Verify a real Xorg login and a separate headless regression job. Record session type, X server process and WM selection owner. An X application on XWayland does not qualify.
- Exercise tiled and floating clients, native menus, panels, keyboard layouts, legacy dialogs, display disconnect, clipboard transfer, rapid client churn and restart while clients exist.
- Replay the same core fixtures as Wayland. Compare focus, reserved areas and pixel geometry. Document protocol-specific differences and test a session with compositing disabled.
