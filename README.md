<div align="center">

<img src="assets/banner.gif" alt="Remember ShareX? Yeah… It's slow. Meet BTShareX." width="100%">

<br>

**Screenshots, recordings and uploads for Windows. Rewritten from scratch in Rust.**

[**Download**](https://github.com/emiralisevik/BTShareX/releases/latest) ·
[Features](#features) ·
[Hotkeys](#hotkeys) ·
[Build](#building-from-source) ·
[Support](#support-the-project)

![Windows 10/11](https://img.shields.io/badge/Windows-10%20%7C%2011-1f1e1c?style=flat-square)
![Rust](https://img.shields.io/badge/Rust-stable-1f1e1c?style=flat-square&logo=rust)
![License](https://img.shields.io/badge/License-GPL--3.0--or--later-1f1e1c?style=flat-square)
![Installer](https://img.shields.io/badge/Installer-8%20MB-1f1e1c?style=flat-square)

</div>

---

BTShareX ("Better ShareX") keeps everything people love about
[ShareX](https://github.com/ShareX/ShareX) and drops the weight. It's one native executable with no
.NET, a GPU-drawn interface, and a keyboard-first design. Most of the time you never open the
window: press a key, capture, done.

<table>
<tr>
<td width="50%"><img src="assets/screens/captures.png" alt="Captures"></td>
<td width="50%"><img src="assets/screens/preview.png" alt="Capture preview with Edit, Copy, Delete, Upload"></td>
</tr>
<tr>
<td align="center"><sub>Every capture in one searchable list</sub></td>
<td align="center"><sub>Click one to zoom in and Edit, Copy, Delete or Upload</sub></td>
</tr>
<tr>
<td width="50%"><img src="assets/screens/command-palette.png" alt="Command palette"></td>
<td width="50%"><img src="assets/screens/hotkeys.png" alt="Hotkeys"></td>
</tr>
<tr>
<td align="center"><sub><kbd>Ctrl</kbd> <kbd>K</kbd> runs any of 80+ actions by name</sub></td>
<td align="center"><sub>Hotkeys, rebindable with one click</sub></td>
</tr>
</table>

## Download

| | |
|---|---|
| [**BTShareX-Setup.exe**](https://github.com/emiralisevik/BTShareX/releases/latest/download/BTShareX-Setup.exe) | Installer, about 8 MB. No admin rights needed. Pick optional sticker packs during setup. |
| [**BTShareX-Portable.zip**](https://github.com/emiralisevik/BTShareX/releases/latest/download/BTShareX-Portable.zip) | Unzip anywhere. Settings and captures stay next to the exe. |

Running the installer again lets you change settings or remove BTShareX.

## Features

**Capture**
- Region, window, monitor, full screen, last region, pre-configured region and window
- Rectangle, ellipse and freehand selection, window and control detection, pixel magnifier
- Draw while selecting: rectangle, arrow, line, pen, text, numbered steps, marker, blur, pixelate
- Scrolling capture that stitches long pages, timed auto capture, delayed capture
- Windows with real transparency and shadows, and windows covered by others
- Text capture: select an area and the text is recognised offline (Windows OCR) and copied

**Record**
- MP4 (H.264 + AAC) through the encoder built into Windows: GPU-accelerated, no FFmpeg needed
- System audio and microphone, mixed and kept in sync
- GIF with per-frame palettes and frame differencing for small files
- Optional FFmpeg codecs (x264, x265, VP9, AV1, NVENC, AMF, Quick Sync), WebM, MKV
- Instant replay: keep the last N seconds in memory and save them after the fact

**Edit**
- Full editor: shapes, arrows, outlined text, speech balloons, steps, magnifier, image and sticker
  layers, smart eraser, blur, pixelate, highlight, spotlight, crop, cut out, rotate, resize
- Animated stickers turn a screenshot into a looping GIF that lasts as long as the sticker
- 50+ image effects with presets, and a beautifier (background, padding, shadow, rounded corners)

**Share**
- 40+ destinations: Imgur, Catbox, Litterbox, Uguu, 0x0.st, Pastebin, GitHub Gist, Amazon S3 and
  S3-compatible storage (R2, B2, MinIO, Wasabi), Azure Blob, Google Drive, Dropbox, OneDrive, Box,
  FTP, SFTP, Nextcloud, Seafile, Pushbullet and more
- ShareX custom uploaders (`.sxcu`) import directly
- URL shorteners, share links, QR codes, watch folders, clipboard upload, drag and drop

**Tools**
Color picker, ruler, pin to screen, QR encode and decode, hash checker, metadata viewer and
stripper, image combiner, splitter, thumbnailer and converter, video converter, directory indexer,
AI image description (OpenAI, Gemini, OpenRouter, Ollama), window inspector and monitor test.

**Small things that add up**
- Notifications show a preview with one-click Copy, Edit, Pin, Upload and Show in folder
- Notifications stay quiet while a game or video runs fullscreen
- 24 languages plus LOLCAT, with right-to-left text for Arabic, Persian and Hebrew
- Light and dark themes that follow Windows
- A single JSON settings file, saved atomically with a backup

## Hotkeys

| Keys | Action |
|---|---|
| <kbd>Ctrl</kbd> <kbd>PrtSc</kbd> | Capture a region and draw on it |
| <kbd>PrtSc</kbd> | Capture the entire screen |
| <kbd>Alt</kbd> <kbd>PrtSc</kbd> | Capture the active window |
| <kbd>Shift</kbd> <kbd>PrtSc</kbd> | Start or stop screen recording (MP4) |
| <kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>PrtSc</kbd> | Record a GIF |
| <kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>T</kbd> | Copy text from the screen (OCR) |
| <kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>P</kbd> | Pin part of the screen on top |
| <kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>C</kbd> | Pick a color from the screen |
| <kbd>Ctrl</kbd> <kbd>K</kbd> | Run any action by name (in the app) |

Every action can be bound to any key, and each hotkey can carry its own workflow: what to do after
capture, where to upload, where to save.

## Command line

```
BTShareX.exe -silent                    start in the tray
BTShareX.exe -RectangleRegion           run any action by name
BTShareX.exe -workflow "My workflow"    run a hotkey's workflow by its name
BTShareX.exe "C:\file.png"              upload a file
BTShareX.exe --renderer=vulkan|glow     force a renderer
```

A second launch hands its arguments to the running instance and exits immediately.

## Own file formats

BTShareX saves PNG and MP4 by default. It also has two formats of its own for archiving:

- **BTI** (`.bti`), lossless images: reversible YCoCg colour transform, median edge prediction and
  context-modelled range coding in parallel stripes. A 1080p screenshot came out at 271 KB, against
  390 KB for a fast PNG, and encoded in 57 ms.
- **BTV** (`.btv`), lossless screen video: unchanged 64×64 tiles cost almost nothing, changed tiles
  use temporal or spatial prediction and a fast rANS coder. Recordings survive a crash.

Both open in BTShareX, which converts them to PNG, MP4 or GIF.

## Building from source

1. Install [Rust](https://rustup.rs) (stable, MSVC toolchain) and the Visual Studio
   "Desktop development with C++" workload.
2. Build and run:
   ```
   cargo run --release
   ```
3. Build the installer and portable zip (needs Python 3); output goes to `dist/`:
   ```
   python tools/package.py
   ```

<details>
<summary>Project layout</summary>

```
src/
  app/        window shell, pages, settings, capture overlay, task pipeline, theme, icons
  editor/     image editor, shapes, CPU renderer (tiny-skia + ab_glyph)
  codec/      BTI, BTV, GIF encoder, rANS and range coders
  upload/     uploaders, ShareX custom uploader engine, S3 signing, FTP
  effects/    image effects and beautifier
  tools/      standalone tools (hash, QR, indexer, metadata, image/video tools, AI)
  lottie/     Telegram/Lottie animated sticker renderer
  capture.rs  GDI, DXGI desktop duplication, PrintWindow, transparent window capture
  record.rs   recorder (Media Foundation MP4, FFmpeg, GIF, BTV, instant replay)
  mfenc.rs    Media Foundation H.264/AAC writer and audio mixer
  setup.rs    installer and uninstaller wizard
setup-stub/   tiny installer stub that unpacks the app
lang/         translations (lang/_strings.json lists every UI string)
assets/       icons and images
```

Icons are generated from vector definitions: `cargo run --release --example gen_icons`.

</details>

## Stickers

Sticker packs are optional and are not bundled. The installer and **Settings → Advanced** download
them from their original public sources: Blob Emoji ([blobs.gg](https://blobs.gg), Apache-2.0),
[Clawd stickers](https://github.com/alwinecor/clawd-stickers) (MIT) and Telegram sticker packs via
[sticker-repo](https://sticker-repo.github.io). Their creators' terms apply.

## License and credits

BTShareX is free software under the **GNU General Public License v3.0 or later**, with one extra
term under section 7(b): copies and forks must keep the credit
*"Based on BTShareX by Emir Ali Sevik, which is based on ShareX by the ShareX Team"*
in their About screen and documentation. Share it, fork it, change it. Just keep the credit.
See [LICENSE](LICENSE).

- Created by **Emir Ali Sevik**
- Based on **[ShareX](https://github.com/ShareX/ShareX)** by the ShareX Team (GPL v3)

## Support the project

BTShareX is free, with no ads and no tracking, and one person keeps it alive. If it saved you some
time, please consider helping out.

- **[Sponsor on GitHub](https://github.com/sponsors/emiralisevik)**
- Bank transfer (Turkey): **EMIR ALI SEVIK**, IBAN `TR77 0082 9000 0949 1640 5602 51`

A star on this repository helps too.
