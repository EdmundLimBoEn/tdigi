# Visual style

Edmund's taste rules for TDIGI. The current dark UI comes from mockup 1 (`docs/mockups/tdigi-1-contest.html`, `docs/mockups/preview-1.png`). Current screens: [replay](references/tdigi-main-replay.png), [listening](references/tdigi-main-listen-full.png), [Settings drawer](references/tdigi-main-settings.png).

## Taste rules

- **Near-black backgrounds.** The current tokens are `--bg: #0b0d12` and scope background `#07080c` in `crates/tdigi-app/ui/monitor.css`.
- **One quiet accent colour.** Use it for selection, focus and the primary action. Today that is mint `--focus: #6ee7b7`. **Pending: redesign prototypes in progress.**
- **Generous spacing.** Give panels and controls room. Dense decode tables are fine inside their pane, but toolbars and drawers should not feel cramped.
- **Elegant type.** Keep the current system sans for labels and a monospace face with tabular numbers for frequencies, times and levels.
- **Classy, based on real app designs.** Match the density and restraint of working SDR apps such as SDR++ ([screenshot](references/sdrpp-main-window.png)) rather than marketing pages.
- **Base new screens on the real app.** Build mockups and screenshots from real TDIGI screens with real data.

## Do not use

- **Red or orange**, except where a semantic warning or error truly needs it. Flag any such use in the PR so Edmund can check it.
- **Cards on cards.** No bordered boxes nested inside bordered boxes. Separate groups with spacing, a single border, or a heading.
- **Giant placeholder boxes or placeholder text.** Show real content, or a short real empty state such as "No decoded messages yet."
- **AI-slop tells:** purple gradients, glows, emoji icons, sparkle icons, rows of three icon cards, uppercase labels everywhere.

## Where the current UI breaks these rules

Edmund's answer on the colours and uppercase labels below, 14 Dec 2026: "make it less shit". **Pending: redesign prototypes in progress.**

Found by reading `monitor.css` and the main screenshots on `0959dca`. Listed for Edmund to judge, not changed here.

- **Uppercase labels:** table headers (`text-transform: uppercase`), the layout tag pill, and the SWL banner.
- **Orange and red:** the Olivia mode colour `--oli: #fbbf24` is amber, PSK is `--psk: #fb923c` orange, RTTY is `--rtty: #fb7185` rose. Listen overlay and status use amber `--warn`. Own-call rows use `--ownfg: #fda4af`, new-DXCC rows use `#fdba74`. Mode colours also carry meaning on the markers, so changing them needs Edmund's call.
- **Title bar gradient:** `linear-gradient(180deg,#171b24,#12151c)`. It is subtle and dark, not purple.
- **Large empty panes:** inactive mode panes show column headers over a large empty area. This is the real empty state, but it reads as a big empty box.

## Waterfall colour map

TDIGI's palette follows mockup 1 ("Palette follows mockup 1 exactly", `docs/NEW-STRINGS.md`, Palette decision). It runs near-black, dark blue, blue, teal-green, yellow, near-white:

`#04060e`, `#081840` (22%), `#125eae` (45%), `#26b886` (65%), `#dae02c` (82%), `#fffff4`

Guidance:

- **Noise floor stays dark** and close to the UI background, so the waterfall sits quietly in the near-black layout.
- **Brightness rises with signal level**, so a stronger signal always looks brighter than a weaker one.
- **Avoid red and orange in the colour map** unless Edmund chooses otherwise. TDIGI's current map already avoids them.
- **Keep the legend** under the scope showing the floor and ceiling in dBFS with the gradient strip.

Reference palettes:

- **SDR++ "Classic"** (`root/res/colormaps/classic.json`): `#000020`, `#000030`, `#000050`, `#000091`, `#1E90FF`, `#FFFFFF`, `#FFFF00`, `#FE6D16`, `#FE6D16`, `#FF0000`, `#FF0000`, then darker reds down to `#4A0000`. Strong signals turn orange and red. [SDR++ colormaps](https://github.com/AlexandreRouma/SDRPlusPlus/tree/349e0591df8f5c080553390b57020314ff0926fc/root/res/colormaps). SDR++ ships 13 maps, including viridis, inferno, magma, plasma, turbo, greyscale and websdr.
- **KiwiSDR default "Kiwi"** (`mkcolormap()` in `web/openwebrx/openwebrx.js`): black to blue, cyan, green, yellow, red, then red with some blue. KiwiSDR offers Kiwi, CSDR, grey, linear, turbo, SdrDx and four custom maps. [Source](https://github.com/jks-prv/KiwiSDR/blob/3b570602a14161188f8c85eede62ab2a70e7ad66/web/openwebrx/openwebrx.js#L5803).

Both defaults use red for the strongest signals. TDIGI's map stops at yellow and white, which fits the no-red rule. **Pending: redesign prototypes in progress.**
