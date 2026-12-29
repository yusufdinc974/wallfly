<p align="center"><img src="assets/icon-512.png" width="96" alt="Wallfly icon"></p>

<h1 align="center">Wallfly</h1>

<p align="center"><b>Every photo you own, on one giant wall you can fly through.</b><br>
Zoom from 50,000 photos down to a single one without a cut. Written in Rust, drawn by your graphics card.</p>

<p align="center">
  <a href="#download"><b>Download</b></a> ·
  <a href="#what-you-can-do">What you can do</a> ·
  <a href="#how-it-stays-fast">How it stays fast</a> ·
  <a href="#questions">Questions</a>
</p>

<p align="center">
  <img src="https://img.shields.io/badge/Windows_%C2%B7_macOS_%C2%B7_Linux-24292f" alt="Windows, macOS and Linux">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-ffb23e" alt="MIT license"></a>
  <img src="https://img.shields.io/badge/uploads-none-2a9d8f" alt="Uploads nothing">
</p>

<p align="center"><img src="docs/demo.webp" width="100%" alt="Flying from a wall of 50,000 photos into one, then watching all of them glide into a rainbow, then searching for istanbul 2023"></p>

<table align="center">
  <tr>
    <td align="center" width="25%"><h3>50,000</h3>photos on screen at once,<br>each one a real photo</td>
    <td align="center" width="25%"><h3>0.6 s</h3>to bring all 50,000 back<br>the next time you start</td>
    <td align="center" width="25%"><h3>1 ms</h3>of processor work per frame<br>while you fly</td>
    <td align="center" width="25%"><h3>0%</h3>processor use<br>when you stop moving</td>
  </tr>
</table>
<p align="center"><sub>Measured on a 4-core Linux machine with painted test pictures. <a href="#check-the-numbers">Run the same test yourself.</a></sub></p>

## Why

You have years of photos and you never look at them. Photo apps show you thirty at a time and make you scroll.

Wallfly shows you all of them. You see whole years at a glance, spot the summer that was all blue, and dive in. No library to set up, no account, no import. Point it at a folder.

## Download

| | |
|---|---|
| **Windows** 10 and 11 | [wallfly-windows-x64.exe](https://github.com/yusufdinc974/wallfly/releases/latest/download/wallfly-windows-x64.exe) |
| **macOS** on Apple silicon | [wallfly-macos-arm64.tar.gz](https://github.com/yusufdinc974/wallfly/releases/latest/download/wallfly-macos-arm64.tar.gz) |
| **Linux** x64 | [wallfly-linux-x64.tar.gz](https://github.com/yusufdinc974/wallfly/releases/latest/download/wallfly-linux-x64.tar.gz) |

It is one file with nothing to install. The files are not signed yet, so Windows may show a blue "protected your PC" box: choose *More info*, then *Run anyway*. On macOS, allow it under *System Settings → Privacy & Security*.

Or build it with [Rust](https://rustup.rs) 1.95 or newer:

```sh
cargo install --git https://github.com/yusufdinc974/wallfly
wallfly ~/Pictures
```

## What you can do

**Fly.** Scroll to zoom, drag to move, click a photo to land on it. Click again and you are back where you were.

**Reshuffle everything.** Press <kbd>Tab</kbd> and every photo glides to a new place: by time, by color, by place or by folder.

<img src="docs/color.jpg" width="100%" alt="50,000 photos sorted into a rainbow">

**Just type.** There is no search button. Type `istanbul 2023`, `march red`, `iphone portrait` or part of a file name, and the photos that match gather while the rest fly off.

<img src="docs/place.jpg" width="100%" alt="735 photos matching istanbul 2023, grouped by country">

**See where you were.** Place names come from the location inside the photo and a city list built into the app. Nothing is looked up online.

**Use what you find.** Copy the picture, open it in your usual app, show it in its folder, or star it.

<details>
<summary><b>All the keys</b></summary>

| | |
|---|---|
| Scroll or pinch | Fly in and out |
| Drag | Move the wall |
| Click a photo | Fly to it, click again to go back |
| Type anything | Search |
| <kbd>Tab</kbd> | Next order |
| Arrow keys | Next photo, or move the wall |
| <kbd>Enter</kbd> | Open in your usual photo app |
| <kbd>Ctrl</kbd> <kbd>C</kbd> | Copy the picture |
| <kbd>Ctrl</kbd> <kbd>D</kbd> | Star it (search `starred` to see them all) |
| <kbd>Esc</kbd> | Step back |
| <kbd>Home</kbd> | See everything |
| <kbd>F5</kbd> | Look for new photos |
| <kbd>F11</kbd> | Full screen |

</details>

## Your photos stay yours

- Wallfly **only reads** your photos. It never moves, renames, edits or deletes one, and a test checks that.
- It has **no network code**: no account, no tracking, no update check.
- Its thumbnails live in one cache folder. Delete that folder and Wallfly is gone without a trace, apart from your stars and settings.

## How it stays fast

- **One draw call.** Every photo is the same square drawn 50,000 times by the graphics card. The glide between orders is worked out there too, so the processor has almost nothing to do.
- **Five sharpness levels.** Each photo has a 16, 64 and 256 pixel thumbnail, then a screen-sized version, then the original. Only what you are looking at is loaded, nearest the middle first.
- **Tiny ones never leave.** All 16-pixel thumbnails stay in graphics memory. 50,000 of them take less space than 20 full photos, so zooming out never shows an empty wall.
- **JPEGs decoded small.** For a thumbnail, Wallfly decodes the photo at a fraction of its size instead of shrinking a full one.
- **Arrivals wait their turn.** Loading happens on other threads, and new pictures reach the graphics card a few milliseconds' worth per frame.

It uses [wgpu](https://wgpu.rs) for drawing and [egui](https://www.egui.rs) for the controls. The interesting parts are [`wall.rs`](src/wall.rs), [`wall.wgsl`](src/wall.wgsl) and [`arrange.rs`](src/arrange.rs).

### Check the numbers

These tools paint a fake library of any size and time it, so you need no photos to try this:

```sh
cargo run --release --example make_library -- demo 50000 640
cargo run --release --example measure -- demo
cargo run --release -- demo
```

| | Windows 11 laptop | 4-core Linux machine |
|---|---|---|
| | i5-12500H, GTX 1650, 144 Hz | no graphics card |
| Pictures (640 px) | 20,000 | 50,000 |
| First start, until every thumbnail is ready | 9 s | 67 s |
| Next start, until all of them are back | 0.3 s | 0.6 s |
| Processor work per frame, flying | 0.4 to 1 ms | 1 ms |
| Processor work per frame, during the first start | 7 to 14 ms | not measured |
| Memory in use | 261 to 351 MB | 805 to 983 MB, graphics included |
| Graphics memory in use | about 760 MB | none |

On both, the cache takes about 9 MB per 1,000 pictures. On the Linux machine, 400 large pictures (12 megapixels, 1 MB each) took 3.8 s, opening one of them sharp took 45 ms, and sorting 50,000 pictures into a new order took 7 to 43 ms. On the laptop, a repeat start took about a second from launch to the full wall.

Real camera files are larger and more detailed than painted ones, so a first start on your own photos takes longer. You can fly around while it reads. If you measure your library, please [share the result](https://github.com/yusufdinc974/wallfly/issues).

## What it does not do

- Edit, tag or organize photos. For editing, look at [RapidRAW](https://github.com/CyberTimon/RapidRAW).
- Recognize faces or things. Search knows dates, places, cameras, colors, shapes and names. Finding things is [coming next](#coming-next).
- Show videos or RAW files. JPEG, HEIC, PNG, WebP, TIFF, GIF and BMP work.
- Use wide-gamut color yet. iPhone photos can look slightly less vivid than on the phone.
- Download from the cloud. Files that OneDrive or iCloud keep only online are skipped, not fetched.

## Coming next

**Search for what is in a photo.** Type `dog` or `beach` and those photos fly together. It will be an optional download that works fully offline, so Wallfly itself stays small and your photos stay yours.

## Questions

**Will it cope with my 200,000 photos?** It is built for that, but 50,000 is the most it has been tested with. Please report how it goes.

**Does it need a gaming computer?** No. Any graphics chip that supports DirectX 12, Vulkan, Metal or OpenGL ES 3 should do.

**Where is the cache?** `%LOCALAPPDATA%\wallfly` on Windows, `~/Library/Caches/wallfly` on macOS, `~/.cache/wallfly` on Linux. Set `WALLFLY_HOME` to keep everything somewhere else, such as a USB stick.

**Why is a photo under the wrong year?** Wallfly trusts the date inside the photo, then a date in its file name, then the file's own date. Chat apps often strip the first.

**Are those real photos in the pictures above?** No. A program in this repository [painted them](examples/make_library.rs), so nobody's private photos are on show. The dates and places in them are invented.

## Help out

Bug reports and ideas are welcome in [issues](https://github.com/yusufdinc974/wallfly/issues). `cargo test --release` runs the tests. Good first things to build: RAW previews, wide-gamut color, video thumbnails, signed downloads.

## Thanks

City names come from [GeoNames](https://www.geonames.org) ([CC BY 4.0](https://creativecommons.org/licenses/by/4.0/)), by way of [all-the-cities](https://github.com/zeke/all-the-cities) and [rrgeo](https://github.com/gx0r/rrgeo). The typeface is [Inter](https://rsms.me/inter/) ([OFL](assets/fonts/OFL.txt)). HEIC photos open thanks to [heic-rs](https://github.com/tbraun96/heic-rs).

[MIT license](LICENSE).
