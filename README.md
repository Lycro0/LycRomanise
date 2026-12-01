<p align="center">
  <img src="assets/logo.png" alt="LycRomanise icon" width="128">
</p>
<h1 align="center">LycRomanise</h1>
<p align="center">
  Synced, word-by-word lyrics on your desktop for whatever is playing, with romanized lyrics for Korean, Japanese and Chinese songs.<br>
  Works with Spotify, Apple Music and any other player.
</p>
<p align="center">
  <a href="https://github.com/Lycro0/LycRomanise/releases/latest"><b>Download for Windows</b></a>
  ·
  <a href="assets/LycRomanise-Trailer.mp4"><b>Watch the trailer</b></a>
</p>
<p align="center">
  <a href="assets/LycRomanise-Trailer.mp4"><img src="assets/LycRomanise-Trailer.webp" alt="LycRomanise trailer: the lyrics strip filling in word by word, romanized Korean and Japanese, four looks, and the full lyrics window" width="100%"></a>
</p>

> Version 3 is a rewrite in Rust. Version 2 was C# and .NET, and version 1 was Python. It's one 18 MB exe, draws on the GPU with Direct2D, runs the strip at 60 frames a second and does nothing while the music is paused. Settings from v2 carry over.

## Download

Get `LycRomanise_Setup.exe` (the installer) or `LycRomanise.exe` (a portable copy) from the [Releases](https://github.com/Lycro0/LycRomanise/releases) page. You don't need .NET, Python, an account or an API key. The app checks for new versions and installs them itself.

Needs Windows 10 (version 2004 or later) or Windows 11, 64-bit.

## What it does

- Shows a lyrics strip on top of your screen, games included. The line being sung fills in word by word.
- Has two strip layouts: Classic, with the next line waiting underneath, and Minimal, with one line.
- Has nine looks to pick from: Classic, Modern, Apple Music, Spotify, Neon, Karaoke, Minimal, Sunset and Mint. Colours, font, outline, word lift and glow can all be changed.
- Opens a full lyrics window like Apple Music's, with the album cover blurred behind lines that scroll with the song. Click a line to jump to it.
- Writes Korean, Japanese and Chinese lyrics in English letters (romaja, romaji and pinyin), and also handles Cyrillic, Greek, Arabic, Hebrew and Hindi.
- Puts duet singers on opposite sides and shows backing vocals and translations under each line.
- Asks ten lyric sources in order: Spicy Lyrics, BiniLyrics, your own files, Musixmatch, Unison, NetEase, LRCLIB, QQ Music, KuGou and Genius.
- Has a web view for phones and tablets, and a transparent page for OBS that uses your strip's look.
- Keeps the song name in `LycRomanise.txt` for OBS text sources.
- Can log in to Spotify to load the next song's lyrics before it starts (optional).

## How to use it

1. Install it and play a song. The lyrics appear on their own.
2. Drag the strip where you want it, then lock it from the tray icon or with Ctrl + Alt + K. Locked, clicks go straight through it.
3. Double-click the strip or press Ctrl + Alt + L for the full lyrics window. Press S there for settings.
4. Right-click the tray icon for settings, to pick other lyrics for a song, or to fix the timing. Ctrl + mouse wheel over the strip nudges the timing for the current song.

## Keyboard shortcuts

| Keys | What they do |
| --- | --- |
| Ctrl + Alt + L | Full lyrics window |
| Ctrl + Alt + K | Lock or unlock the strip |
| Ctrl + Alt + H | Hide or show the strip |
| Ctrl + Alt + Left / Right | Lyrics earlier or later |
| Ctrl + Alt + Space | Play or pause |

In the full lyrics window: Space plays or pauses, F11 goes full screen, Ctrl + plus or minus changes the text size, and Esc closes it.

## Settings

| Page | What is in it |
| --- | --- |
| Now playing | The song, where its lyrics came from, its timing, choose or import lyrics |
| Appearance | Looks, layout, word lift and glow, motion in the full lyrics window, colours, font |
| Lyrics & romanization | Original, romanized or both; translations; backing vocals |
| Lyric sources | Turn sources on or off and reorder them, Spicy Lyrics key, imported lyrics folder |
| Spotify account | Optional login for loading the next song early |
| Strip & window | Lock, width, alignment, hide while paused, hide while the full lyrics window is open, taskbar button |
| Timing | Move the lyrics earlier or later, for all songs or just this one |
| Web view & OBS | Web view and port, the phone and OBS links, the song title file |
| General & about | Start with Windows, updates, keyboard shortcuts |

Changes apply as soon as you make them.

## Your own lyric files

Put `.lrc` (including word-timed enhanced LRC), `.ttml` or `.txt` files in the imported lyrics folder, named `Artist - Title`. Subfolders are searched too. You can also use "Import lyrics file" on the Now playing page while the song plays.

## Using it with OBS

To show lyrics on stream, turn on the web view in Settings and add a Browser source in OBS with the link that ends in `/obs`. The page is transparent and uses your strip's look.

To show only the song name, add a Text (GDI+) source, tick "Read from file" and pick `LycRomanise.txt` from the data folder (`%APPDATA%\LycRomanise`).

## Building it

You need Rust (the MSVC toolchain) and, for the installer, Inno Setup 6.

```powershell
cargo build --release
```

The exe is `target\release\lycromanise.exe`. Pushing a tag such as `v3.0.0` runs the release workflow, which builds the exe and the installer and publishes them with the notes from `Release Notes`.

Settings, logs and remembered lyrics live in `%APPDATA%\LycRomanise`.

Not affiliated with Spotify, Apple, Musixmatch, Spicy Lyrics, Genius or Lyricify.
