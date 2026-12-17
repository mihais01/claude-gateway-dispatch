# Official app icon — Claude Remote Control

Master artwork: [app-icon.svg](app-icon.svg) (1024×1024 rounded tile).

- **Concept:** clay "prompt tile" — terminal chevron `>` plus a detached block cursor `_`, representing a Claude Code prompt and input arriving remotely from the phone.
- **Palette:** clay gradient `#D97757` (mobile brand) → `#BA5B3C` (mobile brandEmphasized); glyph `#FFFFFF`; subtle top-left white highlight and hairline inset border.
- **Geometry (1024 canvas):** tile radius 226; chevron `M336 352 L500 512 L336 672` stroke 88 round caps/joins; cursor rect `(576, 628, 156×88, rx 38)`; all non-whitespace glyph bounds fit inside the Android adaptive-icon 66dp safe circle when scaled to the 108dp layer.
- **Mobile:** legacy launcher mipmaps `mipmap-{mdpi,hdpi,xhdpi,xxhdpi,xxxhdpi}/ic_launcher.png` (48–192 px), adaptive icon `mipmap-anydpi-v26/ic_launcher.xml` with gradient background + vector glyph, and Android 13+ monochrome layer `mipmap-anydpi-v33/ic_launcher.xml`.
- **Server/web:** embedded assets served by `crc-backend` on both listeners: `/favicon.ico` (16/32/48 px), `/favicon.svg`, `/apple-touch-icon.png` (180), `/icons/icon-192.png`, `/icons/icon-512.png`, `/icons/icon-maskable-512.png`, `/manifest.webmanifest`. The dashboard head links them and the header uses `/favicon.svg`.
- **Files:** `app-icon.svg` / `favicon.svg` (rounded tile vector), `app-icon-1024.png` (rounded tile raster), `app-icon-square-1024.png` (full-bleed square vector export), `apple-touch-icon.png`, `icon-192.png`, `icon-512.png`, `icon-maskable-512.png`, `favicon.ico`, `manifest.webmanifest`.
