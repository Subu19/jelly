# Jelly, corrected: one living blob (reviewed by the advisor)

## The direction, fixed
- Not i3 with glass on top. An opinionated macOS-like desktop that turns CachyOS into one fast Rust system.
- The window manager is keyboard-first. Everything else works as well by mouse (hover, click, drag, scroll), and keys still work everywhere.
- One idea runs through it all: a **master blob** at the top centre. Every menu, control, notification and search is a drop of it. Drops neck and snap off like rust-glass's split.gif, then melt back in.
- This is a redesign of behaviour, not a rewrite. The compositor, tiling, glass shader (it can already fuse 8 shapes), springs and GPUI shell stay.

## The top of the screen
- Left: workspaces, with a glass lens that slides between them.
- Centre: the master blob, which shows the clock, active app, media and progress, and morphs between them.
- Right: the essential icons are themselves small drops already budded off the master. A panel grows from its icon, and a brief glass thread ties it back to the master while it opens. The mockups settle exactly how.

## What makes it alive
- **Real physics.** Each drop is a body on its own springs. The neck thickens and thins with distance and speed, then snaps. Nothing like this exists yet; today's blob is one rectangle.
- **The blob is the system.**
  - A notification buds off and is absorbed back.
  - Volume and brightness swell the blob.
  - Plugging in the charger makes it gulp.
  - A download fills it like liquid.
  - Music gives it a soft pulse.
- **Touch.** The blob leans toward a nearby cursor. Pressing dents it, releasing ripples it.
- **Drag to detach.** Pull a drop off and it stays as a pinned widget; fling it back to merge.
- **Scrubbing.** Dragging across the right-side icons morphs one drop from panel to panel.
- **Everything can be interrupted** without a jump. Panels respond in under 120 ms.
- **Windows join in** so it isn't "i3 plus glass": landing squashes, neighbours get nudged aside, and focus shows as a sheen or lift.
- **Keyboard parity.**
  - Super+Space pulls out the search drop.
  - Tab and the arrows move a lens between drops.
  - Esc melts the drop back in.

## Engine rules
- The compositor owns all drop motion. The shell only declares each drop's id, size and anchor and draws its content. Nothing is sent between them on every frame, so content never lags the glass.
- Clicks follow the real fused shape. The same shape maths runs on the CPU and is unit-tested, so the neck and the gaps never eat a click.
- Speed:
  - One backdrop capture per frame for all the drops together.
  - At most 8 shapes.
  - Cheaper glass while moving, full bend at rest.
  - The worst case is measured: 6 drops splitting over a playing video, within 6 ms at 165 Hz.

## System services, headless
- Through D-Bus (zbus): NetworkManager, UPower, logind brightness, MPRIS and notifications.
- bluer for Bluetooth.
- pipewire-rs for sound, on its own thread.
- One live state model with events instead of polling, replacing nmcli and bluetoothctl.

## Order, each with a gate you judge
0. A **live prototype** (not still pictures): the blob and drops with sliders for stiffness, damping and neck. We tune the feel together.
1. Blob engine in the compositor, with physics, fused hit-testing and the worst-case speed test.
2. **Vertical slice:** the new top bar, the sound drop and the search drop. You judge the feel before anything else is built.
3. Services, then the Wi-Fi, Bluetooth, battery, notification and media drops. Widgets are taken out of the first drops as they repeat, not designed up front.
4. A full Settings app: sidebar, searchable, mouse-first.
5. Windows in the motion language, then drag-to-detach widgets.
6. Polish, and the Plasma cleanup list.

Files stay yazi plus COSMIC Files.
