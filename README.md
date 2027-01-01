# Ferrite

A small desktop web browser written in Rust. Pages are rendered by [Servo](https://servo.org),
so there is no Chromium, Electron, Gecko or WebKit inside. The toolbar is drawn with
[egui](https://github.com/emilk/egui) on the same GPU context as the page.

JavaScript runs on SpiderMonkey, which Servo uses. It is Mozilla's engine and is written in C++.

## Running it

Download `ferrite-linux-x86_64` from the latest [CI run](../../actions), then:

    chmod +x ferrite
    ./ferrite https://servo.org

Audio and video need GStreamer. On Arch:

    sudo pacman -S --needed gst-plugins-base gst-plugins-good gst-plugins-bad gst-libav

## Building

    ./get-servo.sh
    cargo build --release

The script downloads Servo 0.9.0 and applies `patches/`, which add Media Source Extensions so that
streaming sites can play video. The first patch is by
[arihant2math](https://github.com/arihant2math/servo), and the media handling is done by
[gstmse-rs](https://gitlab.freedesktop.org/slomo/gstmse-rs). Some fixes
are by [Xabier Rodríguez Calvar](https://github.com/calvaris/servo). Servo's own work on this is in
[servo#22416](https://github.com/servo/servo/issues/22416).

This needs GStreamer 1.24 or newer. Compiling Servo also needs a lot of memory. If the machine has
less than 16 GB, use the CI build, which is made for Arch Linux.

## Keys

| Key | Action |
| --- | --- |
| Ctrl+T, Ctrl+W, Ctrl+Shift+T | New, close, reopen tab |
| Ctrl+Tab, Ctrl+1 to 8 | Switch tab |
| Ctrl+L | Address bar |
| Ctrl+F | Find in page |
| Ctrl+D | Bookmark |
| Ctrl+H | History |
| Ctrl+M | Play the video on this page in mpv |
| Ctrl++, Ctrl+-, Ctrl+0 | Zoom |
| Alt+Left, Alt+Right | Back, forward |
| F11 | Full screen |

`--private` keeps no history, cookies or cache.

## Not there yet

Streaming video is new and experimental. If a video does not play, the ▶ button opens it in mpv
(needs `mpv` and `yt-dlp`).

Downloads, extensions, password saving, and sites that need DRM. Servo is still young, so some
sites will look wrong or not work.
