<p align="center">
  <img src="resources/locket.svg" alt="Locket" width="96" />
</p>

<h1 align="center">Locket</h1>

<p align="center">
  <strong>Locket</strong> is a fast, minimalist Linux photo gallery, video player, and personal media journal crafted for distraction-free browsing in pure Light and Dark themes.
</p>

<p align="center">
  <a href="https://snapcraft.io/locket">
    <img alt="Get it from the Snap Store" src="https://snapcraft.io/en/dark/install.svg" />
  </a>
</p>

## Demo

<p align="center">
  <img src="resources/locket_demo.gif" alt="Locket Demo" width="100%" />
</p>

> Watch the full 1080p60 video: [`locket_ad_6s_1.mp4`](locket_ad_6s_1.mp4).

## Highlights

- **Scroll to Surf Through Media:** Glide effortlessly from one photo, GIF, or video to the next with your scroll wheel.
- **Unified Gallery Timeline:** Browse photos, GIFs, and videos across multiple folders in a clean rounded-square grid with collapsible folder trees and per-folder `Images` and `Videos` views.
- **Faster Video Rendering & Controls:** Hardware-accelerated video playback with hover speed presets (`0.5×`–`2×`), scrubbing, replay, YouTube-style double-click `−10s` / `+10s` seek, and auto-hiding controls in fullscreen Focus Mode.
- **Up to 800% Drag-to-Zoom & Minimap:** Left-click and drag any region on images or live videos to zoom straight into it, pan smoothly in full **Original 1:1** resolution with an auto-hiding viewport minimap, and rotate or flip on the fly.
- **Media Journal (Captions):** Write personal notes, memories, or reflections right beneath any photo or video — turning your gallery into a quiet, searchable private journal.
- **Embedded & External Subtitles (CC):** Automatically lists all embedded container subtitle tracks alongside external `.srt`, `.vtt`, `.ass`, and `.ssa` files in a scrollable `CC` menu, with per-video track memory and instant `S` toggle.
- **Unlimited Hearts & Fuzzy Search:** Shower favorite moments with unlimited hearts (`n ≥ 0`, hover to decrement or reset) and rediscover any memory instantly with fuzzy search across filenames and captions.
- **Pure Light & Dark Themes:** Crisp white Light Mode and neutral charcoal Dark Mode.

## Installation

### Ubuntu App Center / Snap Store (Recommended)

Search **Locket** in the **Ubuntu App Center**, or install via terminal:

```bash
sudo snap install locket
```

*(Optional: grant access to USB/external drives with `sudo snap connect locket:removable-media`.)*

### Build from Source (Ubuntu / Debian)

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
| `C` | Show / hide caption journal bar |
| `S` | Show / hide video subtitles |
| `H` | Add a heart (`+1`) |
| `R` / `Shift+R` | Rotate right / left 90° |
| `+` / `-` / `0` | Zoom in / out / reset to 100% |
