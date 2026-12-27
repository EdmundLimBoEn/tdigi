# Reference screenshots

All images are compressed PNG (palette, max 1400 px wide). Total size is about 1.5 MB.

## SDR++

| Image | Shows | Source |
| --- | --- | --- |
| ![SDR++ main window](sdrpp-main-window.png) | SDR++ main window: module menu on the left, FFT with band plan labels, waterfall in the Classic colour map, Zoom, Max and Min sliders on the right. | SDR++ README screenshot, hosted at https://i.imgur.com/Ter2MQJ.png and linked from [SDRPlusPlus readme.md](https://github.com/AlexandreRouma/SDRPlusPlus/blob/master/readme.md) |
| ![SDR++ UI parts](sdrpp-ui-parts.png) | Same window with the menu, VFO, FFT, waterfall and right menu labelled. | [SDRPlusPlus wiki/ui_parts.png](https://github.com/AlexandreRouma/SDRPlusPlus/blob/master/wiki/ui_parts.png) |

## KiwiSDR

The KiwiSDR project README links these images on kiwisdr.com. That host did not respond from the build box, so the files were downloaded through GitHub's image proxy for the README. The original URLs are listed.

| Image | Shows | Source |
| --- | --- | --- |
| ![KiwiSDR full spectrum](kiwisdr-full-spectrum.png) | Full 0 to 30 MHz view: spectrum on top, band and DX labels, waterfall, control panel. | http://www.kiwisdr.com/README/full.780px.png, from the [KiwiSDR README](https://github.com/jks-prv/KiwiSDR#web-interface-and-built-in-signal-decoder-screenshots) |
| ![KiwiSDR FT8 on 30 m](kiwisdr-ft8-30m.png) | Zoomed FT8 band on 30 m with the FT8 decoder panel open. | http://www.kiwisdr.com/README/FT8.30m.780px.png, same README |
| ![KiwiSDR zoom levels](kiwisdr-zoom-levels.png) | Two zoom levels side by side, z14 on the left and z10 on the right. | http://www.kiwisdr.com/README/z14.OTHR.780px.png, same README |

The README does not date these screenshots. **To confirm** whether they match the current KiwiSDR UI.

## TDIGI

Captured on the build box with the repo's Xvfb smoke path, `scripts/smoke-ui.sh`, at 1440×900.

| Image | Shows | Source |
| --- | --- | --- |
| ![TDIGI main replay](tdigi-main-replay.png) | Main `0959dca`, file replay of FT8 and FT4. | `scripts/smoke-ui.sh` output `tdigi-replay.png` |
| ![TDIGI main listening](tdigi-main-listen-full.png) | Main `0959dca`, listening with the full IQ span. | `scripts/smoke-ui.sh` output `listen-full.png` |
| ![TDIGI main zoomed](tdigi-main-listen-zoom.png) | Main `0959dca`, after zoom and pan. The waterfall is nearly empty because zoom clears its history. | `scripts/smoke-ui.sh` output `listen-zoom.png` |
| ![TDIGI PR 39 zoomed](tdigi-pr39-listen-zoom.png) | PR #39 branch `a27acc3`, same step. Zoomed history is kept and aligned. | `scripts/smoke-ui.sh` run on PR #39 (`a27acc3`), 13 Dec 2026 |
| ![TDIGI Settings drawer](tdigi-main-settings.png) | Main `0959dca`, Settings drawer, General tab, with no source chosen. | `scripts/smoke-ui.sh` output `settings-general.png` |

## Source code consulted

- SDR++ commit [`349e059`](https://github.com/AlexandreRouma/SDRPlusPlus/tree/349e0591df8f5c080553390b57020314ff0926fc): `core/src/gui/main_window.cpp`, `core/src/gui/widgets/waterfall.cpp`, `root/res/colormaps/`.
- KiwiSDR commit [`3b57060`](https://github.com/jks-prv/KiwiSDR/tree/3b570602a14161188f8c85eede62ab2a70e7ad66): `web/openwebrx/openwebrx.js`, `web/kiwi/kiwi.js`. The older repo [jks-prv/Beagle_SDR_GPS](https://github.com/jks-prv/Beagle_SDR_GPS) is archived.
