# Rustash logo

Chosen mark: **Concept B, "R-Forward"**. It is a monoline geometric R whose leg is a one-way arrow pointing down and to the right. The spec is Nova's 2026-12-03 logo handoff. Concepts A and C stay in `concepts/` as a record.

Open `index.html` to see everything: the final export set, small-size before/after views, tray glyphs, and the original three-concept comparison. The page has no network dependencies and works from `file://`.

## Layout

| Path | What |
|---|---|
| `build.py` | Generator. All geometry lives here. |
| `concepts/concept-{a,b,c}/` | Phase-1 SVG masters for all three concepts |
| `export/svg/` | Final B masters. Includes icon-1024/32/24/22/16, glyph-64/32/24/16, mono, symbolic-16, tray-16/24/32 (currentColor, light and dark), lockups, favicon, oauth and social. |
| `export/png/`, `export/*.ico`, `export/*.png` | Rasters, `icon.ico`, `favicon.ico`, `google-oauth-120.png`, `social-1280x640.png` |
| `previews/` | Headless-Chromium screenshots of `index.html` in light and dark |

The export step also writes these files outside this folder:

- **`src-tauri/icons/`:**
  - `icon.svg`, `32x32.png`, `128x128.png`, `128x128@2x.png`, `icon.png` (512)
  - `icon.ico`: 16/24/32 come from the hand-tuned masters, 48/64/256 from the 1024 master. All frames are PNG.
  - `hicolor/…/apps/rustash.png` at 16 to 512 px, `hicolor/scalable/apps/rustash.svg`, `hicolor/symbolic/apps/rustash-symbolic.svg`
  - `tray/` with `tray.svg` and `tray-{light,dark}-{16,24,32}.png`
- **`site/`:** `favicon.svg` (icon-32 geometry, with lifted gradient stops under `prefers-color-scheme: dark`) and `favicon.ico` (16/32)

## Rebuild

```sh
# Inter is not vendored. Unzip the official release somewhere outside the repo:
#   https://github.com/rsms/inter/releases/download/v4.1/Inter-4.1.zip
RUSTASH_INTER_DIR=/path/to/Inter-4.1 python3 design/logo/build.py --export
```

Requirements: Python 3 with `fontTools` and `Pillow`, plus `rsvg-convert`.

Run without `--export` to regenerate only the concept masters and `index.html`. Do not run `cargo tauri icon` over these files. It would replace the hand-tuned 16/24/32 frames in `icon.ico`. If you do run it, re-run the export afterwards.

## Rules worth keeping

- **Small sizes are separate hand-tuned masters.** Never downscale the 1024 master for them. Strokes sit on whole pixels.
  - 16 px keeps an arrow hint: an open-corner foot made of whole-pixel rects.
  - 24 and 32 px keep the full arrowhead.
  - 22 px is the 24 px master moved (−1, −1) onto a 22 px canvas, not scaled.
- **Tray glyphs are their own edge-to-edge masters** (`tray-16/24/32`). They are not the in-container glyph. Use white on dark and `#16181d` on light, chosen at runtime.
- **Never put the R inside a circle**, which would push it toward the Rust logo or a "®".

## Fonts and licence

The wordmark and the social-preview tagline are **converted to outlines**. No font file ships in this repo, and no file needs a font at runtime.

- **Wordmark:** Inter Display SemiBold 4.001, tracking −0.02 em, GPOS kerning applied.
- **Tagline:** Inter Regular 4.001.

Inter is © 2016 The Inter Project Authors (https://github.com/rsms/inter). It is licensed under the **SIL Open Font License, Version 1.1** (https://openfontlicense.org). The OFL allows embedding and converting glyphs to outlines in artwork. The outlined paths are not a Font Software distribution.
