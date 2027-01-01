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

    cargo build --release

Compiling Servo needs a lot of memory. If the machine has less than 16 GB, use the CI build.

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

Servo has no Media Source Extensions, so the players on YouTube, Niconico and similar sites
cannot work. The ▶ button opens the video in mpv instead (needs `mpv` and `yt-dlp`).

Downloads, extensions, password saving, and sites that need DRM. Servo is still young, so some
sites will look wrong or not work.
