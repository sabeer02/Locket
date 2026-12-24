<p align="center">
  <img src="resources/locket.svg" alt="Locket" width="96" />
</p>

<h1 align="center">Locket</h1>

<p align="center">
  <strong>Locket</strong> is a fast, minimalist Linux media viewer crafted for distraction-free browsing across pure Light and Dark themes. Bring photos, GIFs, and videos together into one clean timeline, drag-to-zoom into fine details, shower favorite moments with unlimited hearts, tuck private thoughts into captions, and rediscover any memory instantly with fuzzy search.
</p>

## Demo

<p align="center">
  <img src="resources/locket_demo.gif" alt="Locket Demo" width="100%" />
</p>

> Watch the full 1080p60 video: [`locket_ad_6s_1.mp4`](locket_ad_6s_1.mp4).

## Highlights

- **Unified Timeline:** Browse photos, GIFs, and videos across multiple folders in a clean rounded-square grid with per-folder `Images` and `Videos` sub-sections.
- **Blurred Lightbox & Focus Mode:** Aspect-ratio-preserving viewer with scroll navigation and fullscreen Focus Mode (`Fit`, `Fill Page`, `Original 1:1`).
- **Drag-to-Zoom, Rotate & Flip:** Left-click and drag any region on images or live videos to zoom straight into it, plus `±` zoom, rotate left/right, and horizontal/vertical flip.
- **Video Controls:** Playback speed hover menu (`0.5×`–`2×`), scrubber, mute, and YouTube-style double-click `−10s` / `+10s` seek.
- **Subtitles:** Add an `.srt`, `.vtt`, `.ass` or `.ssa` file to any video from the `CC` menu. Locket remembers it and never modifies your files.
- **Unlimited Hearts:** Tap to add any number of hearts (`n ≥ 0`) to rank your favorites; hover the heart pill to decrement or reset.
- **Private Captions & Fuzzy Search:** Jot down personal notes under any media item and instantly search across filenames and captions.
- **Two Themes Only:** Pure white Light Mode and neutral charcoal Dark Mode.

## Installation (Ubuntu / Debian)

```bash
git clone https://github.com/sabeer02/Locket.git
cd Locket
chmod +x install.sh
./install.sh
```

`install.sh` will automatically:
1. Install required system packages (`gtk4`, `libmpv`, `sqlite3`, `epoxy`, `ffmpeg`, `pkg-config`, `libgdk-pixbuf2.0-bin`).
2. Install Rust via `rustup` if missing.
3. Build the optimized release binary and install it to `~/.local/bin/locket`.
4. Install the Locket icons into `~/.local/share/icons/hicolor/`.
5. Add **Locket** to your Ubuntu Applications menu (`~/.local/share/applications/io.local.Locket.desktop`).

Once installed, press **Super**, search **Locket**, and launch (you can also pin it to your dock).

## Keyboard Shortcuts

| Shortcut | Action |
| :--- | :--- |
| `Ctrl+B` | Collapse / expand Explorer sidebar |
| `Ctrl+F` | Focus fuzzy search bar |
| `Ctrl+R` | Manually sync added folders |
| `Esc` | Exit Focus Mode or close viewer |
| `←` / `→` or Scroll | Previous / next media item |
| `Space` | Play / pause video |
| `F` | Toggle fullscreen Focus Mode |
| `C` | Show / hide caption bar |
| `S` | Show / hide video subtitles |
| `H` | Add a heart (`+1`) |
| `R` / `Shift+R` | Rotate right / left 90° |
| `+` / `-` / `0` | Zoom in / out / reset to 100% |
