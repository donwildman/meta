# Meta

Meta is a Windows desktop app for editing track metadata in a **Traktor `.nml` collection**. It can also set album art: it searches Google Images and writes the image you pick straight into the MP3.

# Why
I've recently switched to Djay Pro 6, which is awesome, BUT, it lacks metadata editing capability - I often want to remove a track from the playlist, or change the order, but I can't do that without opening Traktor, where my playlists were first created. Having two DJ apps open at athe same time sounds like a crash waiting to happen, and I'm not going to risk that at a live event.
I can run this app in the background and not have to worry about system resources.

![Meta with a track selected: playlists, track list, metadata editor and album art search](docs/screenshot.png)

## Features

- **Open a collection** in four ways: the *Open* button (Ctrl+O), drag-and-drop onto the window, double-clicking a `.nml` file (the installer registers the file type), or *Open with → Meta*.
- **Single instance.** Opening another collection while Meta is running sends it to the window that's already open.
- **Remembers the last collection** and opens it on the next launch. It keeps no other history.
- **Three columns:**
  1. **Playlists**: Traktor's folder/playlist tree, plus *All tracks* (the whole collection). Smartlists are shown but can't be listed, because Traktor evaluates them.
  2. **Tracks**: listed in playlist order as `Artist - Title`.
     - Filter box (Ctrl+F).
     - Drag a track to move it up or down.
     - Right-click → **Remove from this Playlist** (or press Delete). This removes it from the playlist only, never from the collection.
     - Tracks the collection no longer contains appear in italics.
  3. **Metadata & image browser.**
     - Editable fields: Title, Artist, Album, Track #, Remixer, Producer, Genre, Label, Mix, Release date, Rating, Comment and Comment 2.
     - Read-only: BPM, key, duration, bitrate and file path.
     - Changes save when you press Enter or leave a field. Esc reverts the field.
- **Album art.**
  - The image button (Ctrl+I) is only active once a track is selected. It searches Google Images for "Artist Title" and shows the first 10 results in a horizontally scrolling strip.
  - Clicking a result downloads the full-size image and embeds it in the MP3 as the ID3 front cover. Images that aren't JPEG/PNG, or are over 1400 px, are converted to a JPEG of at most 1400 px.
  - The confirmation toast offers **Undo**, which restores the previous cover.
  - Selecting a different track clears and disables the panel. You start a new search each time.
- **Undo / redo** (Ctrl+Z / Ctrl+Y) for metadata edits, removals and reordering.
- Warm off-white **light theme** and near-black **dark theme**, toggled in the top bar. It follows the system theme until you choose one.
- A 5-second **splash screen** at startup.

## How saving works

- Every change is written back to the `.nml` file automatically, about 0.35 s after you stop editing. The top bar shows *Saving… / Saved*.
- **The file is preserved exactly.** Anything Meta doesn't change is written back byte-for-byte, including cue points, analysis data, formatting and entity escaping. Only the attributes you edit are rewritten.
- **Writes are atomic.** Meta writes to `collection.nml.meta-tmp`, then swaps it in, so a crash can't leave a half-written collection.
- **Backup.** The first save of each session copies the original to `collection.nml.bak`, next to the collection.
- **Conflict detection.** If another program (usually Traktor) changes the file while Meta has it open, Meta refuses to overwrite it and offers to reload.
- **Edited tracks are marked as modified.** Their `MODIFIED_DATE`/`MODIFIED_TIME` are updated (in UTC).
- **Album art** goes into the MP3 through a temporary copy that is then swapped in. Meta also clears the track's `COVERARTID` in the collection, so Traktor doesn't keep showing its old cached cover.

### Intended use: editing without Traktor

Meta is meant to be used **instead of opening Traktor** to tidy up metadata, playlists and album art. Traktor is normally closed while you work in Meta, so the two programs never compete for the collection file. Everything saves automatically: there is no Save button.

| Change | When it is written |
|---|---|
| Metadata fields | when you press Enter or leave the field (colour and rating: on click), then saved to the `.nml` within about 0.35 s |
| Playlist reorder / remove | immediately, to the `.nml` |
| Album art | immediately, into the MP3 (the track's `COVERARTID` is also cleared in the `.nml`) |
| Undo / redo | saved the same way |

**When you next open Traktor**, it reads the updated collection at startup and shows all changes. If a new cover doesn't appear, right-click the track in Traktor → *Import Tags from File*.

**If Traktor happens to be open at the same time** (not the intended workflow, but worth knowing about):
- Traktor only reads the collection at startup, so it won't show Meta's changes until it's restarted.
- When Traktor quits, it saves its own copy of the collection, which overwrites anything Meta changed in the meantime.
- In the other direction Meta is protected: if Traktor (or anything else) changes the file while Meta has it open, Meta shows a red banner and won't overwrite it until you reload.

The `collection.nml.bak` copy, made once per session before the first save, is always there if you need to go back.

## Google image search notes

Google has no free official image-search API, so Meta loads the normal Google Images results page in a hidden built-in browser window and reads the first 10 results from it. Two consequences:

- Google sometimes shows an "unusual traffic" or consent page. Meta then shows **Verify in browser window**. Solve it once and the results appear automatically. The cookie is kept, so later searches stay hidden.
- This depends on Google's page layout and may stop working if Google changes it. The extraction logic is in `src-tauri/src/search.js`. If no full-size URL is found, Meta falls back to the visible thumbnails.

## Install

Run `Meta_1.0.0_x64-setup.exe`. It installs for the current user, so no admin rights are needed, and registers `.nml` files. It requires the Microsoft Edge WebView2 Runtime, which Windows 10/11 already include (the installer bootstraps it if it's missing).

## Build from source

Prerequisites (Windows 10/11, x64):

| Tool | Notes |
|---|---|
| Rust (stable, MSVC) | `winget install Rustlang.Rustup` |
| Visual Studio Build Tools, "Desktop development with C++" | MSVC compiler + Windows SDK |
| Node.js 18+ | only for the Tauri CLI (there is no frontend build step) |
| WebView2 Runtime | preinstalled on Windows 10/11 |

```powershell
npm install            # installs the Tauri CLI (the only npm dependency)
npm run dev            # run in development mode
npm run build          # release build + NSIS installer
```

Output:

- App: `src-tauri\target\release\meta.exe`
- Installer: `src-tauri\target\release\bundle\nsis\Meta_1.0.0_x64-setup.exe`

NSIS is downloaded automatically by the Tauri CLI on the first build.

### Tests

```powershell
cd src-tauri
cargo test
```

The unit tests cover:

- lossless XML round-trips and escaping
- the playlist tree and track order
- remove, move and undo/redo, including emptying a playlist
- metadata edits (creating missing elements, clearing fields, rating)
- album-art write, undo and restore on a real MP3 file layout

**Read-only check against a real collection.** This never writes anything:

```powershell
$env:META_TEST_NML = "C:\Users\you\Documents\Native Instruments\Traktor 4.1.0\collection.nml"
cargo test --release real_collection -- --ignored --nocapture
```

**Sample collection** with real silent MP3s, for trying things out safely (needs ffmpeg):

```powershell
python scripts\make_sample.py C:\temp\meta-sample
```

## Project layout

```
src/                 Frontend (plain HTML/CSS/JS, no framework or bundler)
  index.html         Main window
  splash.html        Splash screen
  styles.css         Light/dark themes and layout
  app.js             UI logic: tree, virtualised track list, drag reorder, editing, image search
  logo.svg
src-tauri/
  src/xml.rs         Minimal lossless XML tree (raw attribute values kept verbatim)
  src/nml.rs         Traktor collection model: tree, tracks, edits, playlist ops, undo/redo
  src/art.rs         ID3v2 cover art read/write (safe temp-file swap)
  src/search.js      Script injected into the hidden Google Images window
  src/lib.rs         Tauri commands, background saver, single instance, splash, drag-drop
  tauri.conf.json    Windows, CSP, bundle and file association
docs/screenshot.png  README screenshot
assets/logo.svg      Logo source (icons generated with `npx tauri icon assets/logo.svg -o src-tauri/icons`)
scripts/make_sample.py
```

Rust dependencies: `tauri` 2.13, `tauri-plugin-single-instance`, `tauri-plugin-dialog`, `serde`/`serde_json`, `id3` 1.17, and `ureq` 3 using Windows' own TLS (SChannel, system certificate store). There's no XML library: the 300-line `xml.rs` gives exact round-trips.

## Settings location

`%APPDATA%\com.meta.traktor-editor\settings.json` stores only the last opened collection path.
