# TDIGI landing page plan: tdigi.k0edl.com

Status: plan only. Nothing is built or deployed. Written 30 Dec 2026.

Layout directions: http://edserve.tail125275.ts.net:8791/tdigi-landing-plan/ (tailnet only).
Placeholder copy is listed in [NEW-STRINGS.md](NEW-STRINGS.md#landing-page-tdigik0edlcom). Edmund writes the final text.

## Goal and audience

Give licensed radio amateurs one page that shows what TDIGI is, what it decodes, which receivers and radios it takes, and where to get it. The audience is hams who already run FT8, FT4 or CW and may own an RTL-SDR, a KiwiSDR, or a radio with USB audio. The page shows only what someone can get today. It does not show planned features such as logging, DX cluster or satellite passes.

## Page sections, in order

1. **Hero: liquid-metal header.** TDIGI melts in the bismuth Draw style, then KØEDL is cast like a printer in the Recoil sequence (`?seq=1`). Scroll drives it. Whether the chrome "by" appears (`?by=0` or `?by=1`) is still Edmund's call. The header demo carries poster captions ("TDIGI liquid chrome", "Specimen", "Form 01", "Mirror mercury", corner marks). The landing page should drop them unless Edmund wants them.
2. **Intro and download.** Name, one-line description, "Transmit is off by default", and the download button.
3. **What TDIGI does.** Real screenshots of the Pro Mac "Call history" UI (`docs/review/call-history/desktop-1440.png`, `desktop-1280.png` on `integration/7760-field-2026-12-30` / PR #332). Modes: FT8, FT4, CW, JS8Call, RTTY, PSK31, Olivia. Also Listen and tune, several decoder slices from one wideband input, and session recording. A short recorded clip of the waterfall and decodes is optional and only if it is captured from the real app.
4. **Supported radios and SDRs.** From the README and `docs/RADIOS.md`: IQ files, `rtl_tcp`, SoapySDR, KiwiSDR and Web-888, OpenHPSDR, TCI, SmartSDR (experimental), USB audio with CAT presets, and the IC-7760 through CI-V and receive audio. Keep the README's caveats: the Linux AppImage omits SoapySDR; JS8Call needs a separately installed decoder; several radios are not yet checked on hardware (IC-7760 physical test pending in the README, G90 untested, Web-888 pending, SmartSDR tested on loopback only). Don't present those as verified.
5. **Platforms and download.** macOS (Apple Silicon), Linux (Debian, Arch, AppImage, x86_64), Windows (x86_64). See "Downloads" below.
6. **Open source and links.** GPL-3.0-or-later, GitHub repo EdmundLimBoEn/tdigi, issues, radio notes.
7. **Footer.** "TDIGI by Edmund Lim, KØEDL", link to k0edl.com, licence.

## Layout directions

- **A · Stage.** Full-screen header, then a centred intro, one large screenshot, modes, radios, download list, source. Most spacious.
- **B · Split.** Header plays to the lockup, intro directly below, then alternating screenshot-and-text rows, radios and download side by side.
- **C · Sequence.** Header, then a sticky text column beside the screenshots, a strip of header stills, and one spec list. Reads like documentation.

## Downloads today

There are no GitHub Releases on EdmundLimBoEn/tdigi (checked 30 Dec 2026). CI does build packages on branches: `TDIGI-macos-arm64`, `tdigi-deb-x86_64`, `tdigi-arch-x86_64`, `tdigi-appimage-x86_64` and `tdigi-windows-x86_64` artifacts exist, but downloading an artifact needs a GitHub login, and they expire. So the download button cannot point at a public build yet. It needs Edmund's OK to create a GitHub Release.

Interim options until then:
- Button goes to the GitHub repo, with build-from-source instructions.
- Button reads "Download coming soon" and links to the repo.
- Link to a CI run's artifacts page, only as a stopgap, since visitors must sign in to GitHub.

Also: PR #332 (the Pro Mac UI in the screenshots) is still open. The screenshots should match whatever build the download actually gives.

## DNS and hosting

- `dig` is not installed on the box, so NS was read through DNS-over-HTTPS: k0edl.com uses `dakota.ns.cloudflare.com` and `lilyana.ns.cloudflare.com`.
- k0edl.com is on Edmund's own Cloudflare account (the personal Google login): its Pages project `k0edl` has the custom domains k0edl.com and www.k0edl.com, and `practice-k0edl` serves practice.k0edl.com.
- tdigi.k0edl.com has no DNS record yet.
- **Recommendation:** a new Cloudflare Pages project `tdigi-landing` with the custom domain tdigi.k0edl.com, built from a separate small repo (for example EdmundLimBoEn/tdigi-landing) rather than `/site` in the app repo. Why: the header carries large baked assets and its own build, and site edits shouldn't run or wait on the desktop CI matrix. jeremy deploys it, as he does k0edl.com, and confirms before production.

## Tech approach

- Static HTML and CSS, no framework. The header is the existing build from `/home/edmundlim/projects/tdigi-liquid-header` on edserve (branch `bismuth-swarm`, commit `b16fce1`, local only), copied into the site repo once Edmund picks the "by" option.
- The header renders on one WebGL2 canvas. Keep it as one canvas for the whole sequence so no clips are joined and no seams show. Scroll position is the only clock, as in the demo.
- Embed it as the hero section of the page, not an iframe, so scrolling stays native. The hero occupies the header's scroll length; the rest of the page follows after the lockup.
- **Fallback:** if WebGL2 is unavailable or the context is lost, show a still of the final lockup (and optionally the start frame) as an image.
- **Reduced motion:** if `prefers-reduced-motion: reduce` is set, skip the scrub and show the final lockup still, with the intro directly below. No autoplaying motion.
- Load the header script after the first paint. Show the start-frame still immediately as the poster so the hero is never blank.
- Serve images as WebP or AVIF with width variants; lazy-load screenshots below the fold.

## Performance budget

- First view (HTML, CSS, fonts, poster still): under 500 KB transferred.
- Header assets loaded after first paint: aim for under 4 MB. The current header `dist` is about 17 MB including baked textures and lockup PNGs, so textures need compressing (WebP) and unused variants dropped.
- Largest Contentful Paint under 2.5 s on a mid-range phone over 4G; header holds 60 fps while scrolling on a laptop.
- Fonts: two families at most, self-hosted, `font-display: swap`.

## SEO and social image

- Title: "TDIGI by KØEDL" plus a short description (placeholder). Meta description from the README.
- Open Graph and Twitter card, 1200 × 630: the final lockup on near-black, or the lockup beside the app screenshot. No placeholder boxes.
- `sitemap.xml`, `robots.txt`, canonical URL https://tdigi.k0edl.com/. SoftwareApplication structured data with operating systems and licence.

## Analytics

None by default. If Edmund wants counts, Cloudflare Web Analytics is cookieless and needs no banner.

## Open questions for Edmund

1. Recoil with no "by" (`?by=0`) or with the chrome "by" (`?by=1`)?
2. Which layout direction: A Stage, B Split or C Sequence?
3. OK to create a GitHub Release so the download button has real builds? If not, should it link to the repo for now?
4. Keep the poster captions from the header demo, or drop them on the landing page?
