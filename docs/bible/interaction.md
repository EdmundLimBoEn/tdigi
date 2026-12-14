# Interaction

How the waterfall and spectrum should respond to input. TDIGI's scope is the spectrum trace plus the waterfall below it (`crates/tdigi-app/ui/spectrum.js`, `listen.js`).

## Target feel

Edmund on his Arch Linux ThinkPad, 13 Dec 2026: "trackpad pinch zooms into the app, scrolling jitters around and js isnt as smooth or natural as say kiwisdr or sdr__".

| Input | Expected behaviour |
| --- | --- |
| Wheel or two-finger vertical scroll over the spectrum or waterfall | Zooms the waterfall. The frequency under the pointer stays under the pointer. |
| Wheel while hovering the frequency scale (the numbers below the waterfall) | Tunes. Decided by Edmund, 14 Dec 2026. |
| Trackpad pinch over the scope | Zooms the waterfall around the pointer. Never zooms the whole page. |
| Trackpad pinch anywhere else | Does nothing. The page never zooms. |
| Horizontal two-finger swipe, or Shift + scroll | Pans the view sideways. Does not zoom. |
| Click on the scope | Tunes the listener to the clicked frequency. |
| Drag on empty plot | Pans the view. A drag is movement of 4 px or more, so small hand movement on a click still counts as a click. |
| Drag the listen marker or a filter-edge handle | Moves the listening frequency or that filter edge. |

Feel rules:

- **Anchor at the cursor.** After a zoom step, the frequency that was under the pointer is still under the pointer, unless the view hits the edge of the captured span.
- **No jitter.** A zoom or pan never blanks the waterfall, never drops input, and never jumps back. Old rows stay aligned with the new frequency axis.
- **Respond on the input event.** Show the new view immediately and reconcile with the backend afterwards. Do not wait for the backend round trip before drawing.
- **Smooth steps.** Zoom is continuous and proportional to scroll distance, so small trackpad movements give small zoom changes.
- **Always consume the event over the plot.** Call `preventDefault` on wheel events over the scope, including while a view change is in flight, so the page does not scroll or zoom instead.

## Current state (main `0959dca`)

Read from the code on main:

- Wheel over the plot always zooms around the cursor. Horizontal swipes and Shift + scroll are not treated as pan. Any non-zero `deltaY` from a horizontal swipe still zooms.
- Each view change bumps `viewRevision`, and `Scope.update()` and `paintFrame()` clear the waterfall when it changes. The [main zoom screenshot](references/tdigi-main-listen-zoom.png) shows the zoomed waterfall nearly empty, with 3 drawn rows.
- WebKitGTK on Linux handles touchpad pinch itself and applies page zoom.
- Click-to-tune, drag-to-pan, and marker and filter-edge drags work as in the table. `scripts/smoke-ui.sh` checks "Listening scope: zoom, pan, click, captured filter drag".

## Bug history

[PR #39](https://github.com/EdmundLimBoEn/tdigi/pull/39) (branch `fix/waterfall-zoom-smoothness`, open as of 14 Dec 2026) addresses the two reported problems:

- Adds a Linux-only `crates/tdigi-app/src/pinch.rs` that intercepts `GDK_TOUCHPAD_PINCH` before WebKitGTK sees it and forwards the gesture to waterfall zoom around the pointer.
- Normalises wheel deltas and clamps each event to ±300 px. 100 px, one wheel detent, halves or doubles the span.
- Routes Shift + wheel and mostly horizontal swipes to pan, and Ctrl/⌘ + wheel (how Chromium and WebKit report pinch) to zoom.
- Draws a local preview at once and reprojects existing waterfall history to the new range instead of clearing it. See the [PR #39 zoom screenshot](references/tdigi-pr39-listen-zoom.png).
- Not tested on a real touchpad. The PR reports about 125 ms of trace lag.

## What SDR++ does

From SDR++ source at commit `349e059` (11 Dec 2026). Screenshots: [main window](references/sdrpp-main-window.png), [labelled UI parts](references/sdrpp-ui-parts.png).

- **The wheel over the FFT or waterfall tunes, it does not zoom.** With a VFO selected, each wheel step moves the VFO by its snap interval. Shift multiplies the step by 10, Alt by 0.1. With no VFO, the wheel shifts the view by 1/20 of the visible bandwidth. Source: [`main_window.cpp`, "Handle scrollwheel"](https://github.com/AlexandreRouma/SDRPlusPlus/blob/349e0591df8f5c080553390b57020314ff0926fc/core/src/gui/main_window.cpp#L578).
- **Zoom is a vertical "Zoom" slider** in the right-hand menu. Moving it sets the view bandwidth and centres the selected VFO on screen. Same file, [Zoom slider](https://github.com/AlexandreRouma/SDRPlusPlus/blob/349e0591df8f5c080553390b57020314ff0926fc/core/src/gui/main_window.cpp#L615).
- **The frequency scale pans.** Dragging the frequency scale moves the view. The wheel over the scale, or the Left and Right arrow keys while hovering it, shifts the view by 1/20 of the visible bandwidth per step. Source: [`waterfall.cpp`](https://github.com/AlexandreRouma/SDRPlusPlus/blob/349e0591df8f5c080553390b57020314ff0926fc/core/src/gui/widgets/waterfall.cpp#L374).
- **Dragging in the FFT or waterfall moves the selected VFO** to the pointer frequency, snapped to its snap interval. The "WF Single Click" setting makes a single click do the same. Same file, [VFO move](https://github.com/AlexandreRouma/SDRPlusPlus/blob/349e0591df8f5c080553390b57020314ff0926fc/core/src/gui/widgets/waterfall.cpp#L466).
- **VFO edges resize the bandwidth.** Dragging a VFO's left or right edge changes its bandwidth. Same file.
- Trackpad pinch: no handling found in these files. **To confirm** whether SDR++ supports pinch anywhere.

So for zoom, SDR++ is not a model of wheel-to-zoom. Its value as a reference is the layout, the VFO band overlay, and direct manipulation of the VFO.

## What KiwiSDR does

From KiwiSDR source at commit `3b57060` (1 Sep 2026), [`web/openwebrx/openwebrx.js`](https://github.com/jks-prv/KiwiSDR/blob/3b570602a14161188f8c85eede62ab2a70e7ad66/web/openwebrx/openwebrx.js). Screenshots: [full spectrum](references/kiwisdr-full-spectrum.png), [FT8 on 30 m](references/kiwisdr-ft8-30m.png), [zoom levels](references/kiwisdr-zoom-levels.png).

- **Wheel zooms by default**, in whole zoom levels. A right-click-menu setting can switch the wheel to tuning instead, and holding the middle button reverses that choice. See [`canvas_mousewheel_ev`](https://github.com/jks-prv/KiwiSDR/blob/3b570602a14161188f8c85eede62ab2a70e7ad66/web/openwebrx/openwebrx.js#L3307).
- **Mouse wheel zooms around the cursor.** The code passes `evt.pageX` as the zoom centre. See [`zoom_step`](https://github.com/jks-prv/KiwiSDR/blob/3b570602a14161188f8c85eede62ab2a70e7ad66/web/openwebrx/openwebrx.js#L4081), "zoom in or out centered on cursor position, not passband".
- **Trackpad pinch arrives as a wheel event with `ctrlKey`** and zooms centred on the passband instead of the cursor. A two-finger left/right swipe is also treated as zoom to the passband. Same handler.
- **Zoom wheel events are rate-limited to one per 170 ms** (`canvas_mousewheel_rlimit_zoom`).
- **Wheel over the frequency scale adjusts the passband.** No modifier moves both edges, Shift moves the high edge.
- **Click tunes** on mouse-up if there was no drag. Shift-click snaps to the nearest step. A wheel zoom suppresses the tune that would otherwise follow on mouse-up.
- **Desktop drag pans the waterfall** and leaves the tuned frequency alone ("only drag the waterfall -- leave the tuning/passband alone"). See [`canvas_drag`](https://github.com/jks-prv/KiwiSDR/blob/3b570602a14161188f8c85eede62ab2a70e7ad66/web/openwebrx/openwebrx.js#L3054).
- **Touch screens:** two-finger pinch steps zoom once the finger distance changes by more than 25 px. A two-finger swipe tunes.
- The README says the waterfall has "15 levels of zoom (z0 - z14)". [KiwiSDR README](https://github.com/jks-prv/KiwiSDR#web-interface-and-built-in-signal-decoder-screenshots).

KiwiSDR is the closer model for TDIGI: wheel and pinch zoom, click to tune, drag to pan. Two KiwiSDR choices differ from TDIGI's target: pinch zooms to the passband rather than the cursor, and zoom moves in discrete levels.

## Decisions (Edmund, 14 Dec 2026)

- **Pinch zoom anchors at the cursor**, not the passband.
- **The wheel tunes only while hovering the frequency scale**, the frequency numbers below the waterfall. Everywhere else on the spectrum or waterfall, the wheel zooms, anchored at the cursor.
- Still open: the tune step size while hovering the scale, and whether Shift or another modifier changes it.
