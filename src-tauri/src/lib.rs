mod art;
mod nml;
mod xml;

use nml::{Collection, TrackDetails, TrackRow, TreeNode};
use serde::Serialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::sync::Mutex;
use std::time::{Duration, SystemTime};
use tauri::ipc::{InvokeBody, Request, Response};
use tauri::{AppHandle, Emitter, Manager, RunEvent, State, WebviewUrl, WebviewWindowBuilder, WindowEvent};

const SPLASH_MS: u64 = 5000;
const SAVE_DEBOUNCE: Duration = Duration::from_millis(350);
const SEARCH_SCRIPT: &str = include_str!("search.js");
const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Safari/537.36";

// ---------------------------------------------------------------- state

#[derive(PartialEq, Clone, Copy)]
struct Stamp {
    len: u64,
    modified: Option<SystemTime>,
}

fn stamp(path: &Path) -> Option<Stamp> {
    let m = std::fs::metadata(path).ok()?;
    Some(Stamp { len: m.len(), modified: m.modified().ok() })
}

struct Open {
    coll: Collection,
    stamp: Option<Stamp>,
    edits: u64,
    saved: u64,
    backed_up: bool,
}

struct AppState {
    open: Mutex<Option<Open>>,
    /// Serialises writes to disk (background saver vs. explicit flushes).
    save_lock: Mutex<()>,
    save_tx: Mutex<Option<mpsc::Sender<()>>>,
    art_undo: Mutex<Option<(String, Vec<id3::frame::Picture>)>>,
    startup_file: Mutex<Option<String>>,
}

#[derive(Serialize, Clone)]
struct SaveEvent {
    state: &'static str,
    message: String,
}

#[derive(Serialize)]
struct CollectionInfo {
    path: String,
    name: String,
    track_count: usize,
    tree: Vec<TreeNode>,
}

// ---------------------------------------------------------------- settings

#[derive(Serialize, serde::Deserialize, Default)]
struct Settings {
    last_collection: Option<String>,
}

// Resolved on demand: windows can call commands before the setup hook has run.
fn settings_path(app: &AppHandle) -> Option<PathBuf> {
    app.path().app_config_dir().ok().map(|d| d.join("settings.json"))
}

fn read_settings(app: &AppHandle) -> Settings {
    settings_path(app)
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn write_settings(app: &AppHandle, settings: &Settings) {
    let Some(path) = settings_path(app) else { return };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(json) = serde_json::to_string_pretty(settings) {
        let _ = std::fs::write(path, json);
    }
}

// ---------------------------------------------------------------- saving

fn mark_dirty(state: &AppState, open: &mut Open) {
    open.edits += 1;
    if let Some(tx) = state.save_tx.lock().unwrap().as_ref() {
        let _ = tx.send(());
    }
}

fn atomic_write(path: &Path, data: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut name = path.file_name().map(|n| n.to_os_string()).unwrap_or_default();
    name.push(".meta-tmp");
    let tmp = path.with_file_name(name);
    let res = (|| {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(data)?;
        f.sync_all()?;
        drop(f);
        art::replace_file(&tmp, path)
    })();
    if res.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    res
}

/// Writes pending edits to disk. Safe to call from any thread.
fn save_now(app: &AppHandle) -> Result<(), String> {
    let state = app.state::<AppState>();
    let _guard = state.save_lock.lock().unwrap();

    let (path, text, gen, need_backup) = {
        let guard = state.open.lock().unwrap();
        let Some(open) = guard.as_ref() else { return Ok(()) };
        if open.edits == open.saved {
            return Ok(());
        }
        if stamp(&open.coll.path) != open.stamp {
            let msg = "The collection file was changed by another program (is Traktor running?). Your latest edits were not saved.".to_string();
            let _ = app.emit("save-state", SaveEvent { state: "conflict", message: msg.clone() });
            return Err(msg);
        }
        (open.coll.path.clone(), open.coll.serialize(), open.edits, !open.backed_up)
    };

    let _ = app.emit("save-state", SaveEvent { state: "saving", message: String::new() });
    if need_backup {
        let mut name = path.file_name().map(|n| n.to_os_string()).unwrap_or_default();
        name.push(".bak");
        if let Err(e) = std::fs::copy(&path, path.with_file_name(name)) {
            let msg = format!("Could not create a backup before saving: {e}");
            let _ = app.emit("save-state", SaveEvent { state: "error", message: msg.clone() });
            return Err(msg);
        }
    }
    if let Err(e) = atomic_write(&path, text.as_bytes()) {
        let msg = format!("Saving failed: {e}");
        let _ = app.emit("save-state", SaveEvent { state: "error", message: msg.clone() });
        return Err(msg);
    }
    let mut guard = state.open.lock().unwrap();
    if let Some(open) = guard.as_mut() {
        if open.coll.path == path {
            open.saved = open.saved.max(gen);
            open.stamp = stamp(&path);
            open.backed_up = true;
        }
    }
    let _ = app.emit("save-state", SaveEvent { state: "saved", message: String::new() });
    Ok(())
}

fn start_saver(app: AppHandle) -> mpsc::Sender<()> {
    let (tx, rx) = mpsc::channel::<()>();
    std::thread::spawn(move || {
        while rx.recv().is_ok() {
            // Debounce: wait until edits pause.
            loop {
                match rx.recv_timeout(SAVE_DEBOUNCE) {
                    Ok(()) => continue,
                    Err(mpsc::RecvTimeoutError::Timeout) => break,
                    Err(mpsc::RecvTimeoutError::Disconnected) => return,
                }
            }
            let _ = save_now(&app);
        }
    });
    tx
}

// ---------------------------------------------------------------- helpers

fn with_open<T>(state: &AppState, f: impl FnOnce(&mut Open) -> Result<T, String>) -> Result<T, String> {
    let mut guard = state.open.lock().unwrap();
    let open = guard.as_mut().ok_or("No collection is open.")?;
    f(open)
}

fn is_nml(arg: &str) -> bool {
    arg.to_ascii_lowercase().ends_with(".nml") && Path::new(arg).is_file()
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn percent_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 3);
    for &b in s.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn focus_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
    if let Some(s) = app.get_webview_window("splash") {
        let _ = s.close();
    }
}

// ---------------------------------------------------------------- commands

#[tauri::command]
async fn initial_file(app: AppHandle, state: State<'_, AppState>) -> Result<Option<String>, String> {
    if let Some(f) = state.startup_file.lock().unwrap().take() {
        return Ok(Some(f));
    }
    Ok(read_settings(&app).last_collection.filter(|p| Path::new(p).is_file()))
}

#[tauri::command]
async fn pick_collection(app: AppHandle) -> Result<Option<String>, String> {
    use tauri_plugin_dialog::DialogExt;
    let mut dialog = app
        .dialog()
        .file()
        .set_title("Open Traktor collection")
        .add_filter("Traktor collection", &["nml"]);
    if let Some(w) = app.get_webview_window("main") {
        dialog = dialog.set_parent(&w);
    }
    let picked = dialog.blocking_pick_file();
    Ok(picked.and_then(|p| p.into_path().ok()).map(|p| p.to_string_lossy().into_owned()))
}

#[tauri::command]
async fn open_collection(app: AppHandle, state: State<'_, AppState>, path: String) -> Result<CollectionInfo, String> {
    // Make sure edits to the previous collection are on disk first.
    save_now(&app)?;
    let p = PathBuf::from(&path);
    let coll = Collection::load(&p)?;
    let info = CollectionInfo {
        name: p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
        path: path.clone(),
        track_count: coll.track_count(),
        tree: coll.tree(),
    };
    *state.open.lock().unwrap() = Some(Open { stamp: stamp(&p), coll, edits: 0, saved: 0, backed_up: false });
    *state.art_undo.lock().unwrap() = None;
    write_settings(&app, &Settings { last_collection: Some(path) });
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.set_title(&format!("Meta — {}", info.name));
    }
    Ok(info)
}

#[tauri::command]
async fn get_tree(state: State<'_, AppState>) -> Result<Vec<TreeNode>, String> {
    with_open(&state, |o| Ok(o.coll.tree()))
}

#[tauri::command]
async fn get_tracks(state: State<'_, AppState>, id: String) -> Result<Vec<TrackRow>, String> {
    with_open(&state, |o| o.coll.tracks(&id))
}

#[tauri::command]
async fn get_details(state: State<'_, AppState>, key: String) -> Result<TrackDetails, String> {
    with_open(&state, |o| o.coll.details(&key))
}

#[tauri::command]
async fn update_track(state: State<'_, AppState>, key: String, changes: HashMap<String, String>) -> Result<TrackRow, String> {
    with_open(&state, |o| {
        let (row, changed) = o.coll.update_track(&key, &changes)?;
        if changed {
            mark_dirty(&state, o);
        }
        Ok(row)
    })
}

#[tauri::command]
async fn remove_from_playlist(state: State<'_, AppState>, id: String, index: usize) -> Result<Vec<TrackRow>, String> {
    with_open(&state, |o| {
        o.coll.remove_from_playlist(&id, index)?;
        mark_dirty(&state, o);
        o.coll.tracks(&id)
    })
}

#[tauri::command]
async fn move_track(state: State<'_, AppState>, id: String, from: usize, to: usize) -> Result<Vec<TrackRow>, String> {
    with_open(&state, |o| {
        if from != to {
            o.coll.move_in_playlist(&id, from, to)?;
            mark_dirty(&state, o);
        }
        o.coll.tracks(&id)
    })
}

#[tauri::command]
async fn undo(state: State<'_, AppState>) -> Result<Option<String>, String> {
    with_open(&state, |o| {
        let r = o.coll.undo()?;
        if r.is_some() {
            mark_dirty(&state, o);
        }
        Ok(r)
    })
}

#[tauri::command]
async fn redo(state: State<'_, AppState>) -> Result<Option<String>, String> {
    with_open(&state, |o| {
        let r = o.coll.redo()?;
        if r.is_some() {
            mark_dirty(&state, o);
        }
        Ok(r)
    })
}

#[derive(Serialize)]
struct History {
    can_undo: bool,
    can_redo: bool,
}

#[tauri::command]
async fn history(state: State<'_, AppState>) -> Result<History, String> {
    with_open(&state, |o| {
        let (can_undo, can_redo) = o.coll.history();
        Ok(History { can_undo, can_redo })
    })
}

#[tauri::command]
async fn read_art(key: String) -> Result<Response, String> {
    let path = nml::key_to_path(&key);
    let bytes = tauri::async_runtime::spawn_blocking(move || art::read_cover(&path))
        .await
        .map_err(|e| e.to_string())??;
    Ok(Response::new(bytes))
}

#[tauri::command]
async fn write_art(state: State<'_, AppState>, request: Request<'_>) -> Result<(), String> {
    let key = request
        .headers()
        .get("x-track-key")
        .and_then(|v| v.to_str().ok())
        .map(percent_decode)
        .ok_or("Missing track key.")?;
    let InvokeBody::Raw(bytes) = request.body() else {
        return Err("Expected image bytes.".into());
    };
    let bytes = bytes.clone();
    let path = nml::key_to_path(&key);
    let previous = tauri::async_runtime::spawn_blocking(move || art::write_cover(&path, &bytes))
        .await
        .map_err(|e| e.to_string())??;
    *state.art_undo.lock().unwrap() = Some((key.clone(), previous));
    // Traktor caches covers by COVERARTID; drop it so the stale image isn't shown.
    let _ = with_open(&state, |o| {
        if o.coll.clear_cover_cache(&key)? {
            mark_dirty(&state, o);
        }
        Ok(())
    });
    Ok(())
}

#[tauri::command]
async fn undo_art(state: State<'_, AppState>, key: String) -> Result<(), String> {
    let previous = {
        let mut g = state.art_undo.lock().unwrap();
        match g.take() {
            Some((k, pics)) if k == key => pics,
            other => {
                *g = other;
                return Err("Nothing to undo for this track.".into());
            }
        }
    };
    let path = nml::key_to_path(&key);
    tauri::async_runtime::spawn_blocking(move || art::replace_pictures(&path, previous))
        .await
        .map_err(|e| e.to_string())??;
    Ok(())
}

#[tauri::command]
async fn fetch_image(url: String) -> Result<Response, String> {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err("Invalid image address.".into());
    }
    let bytes = tauri::async_runtime::spawn_blocking(move || -> Result<Vec<u8>, String> {
        use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .tls_config(TlsConfig::builder().provider(TlsProvider::NativeTls).root_certs(RootCerts::PlatformVerifier).build())
            .timeout_global(Some(Duration::from_secs(20)))
            .user_agent(USER_AGENT)
            .build()
            .into();
        let mut resp = agent
            .get(&url)
            .header("Accept", "image/avif,image/webp,image/png,image/jpeg,image/*;q=0.8,*/*;q=0.5")
            .header("Referer", "https://www.google.com/")
            .call()
            .map_err(|e| format!("Download failed: {e}"))?;
        resp.body_mut()
            .with_config()
            .limit(25 * 1024 * 1024)
            .read_to_vec()
            .map_err(|e| format!("Download failed: {e}"))
    })
    .await
    .map_err(|e| e.to_string())??;
    Ok(Response::new(bytes))
}

#[tauri::command]
async fn search_images(app: AppHandle, query: String) -> Result<(), String> {
    let url = format!("https://www.google.com/search?q={}&udm=2&hl=en", percent_encode(&query));
    let url: tauri::Url = url.parse().map_err(|e| format!("{e}"))?;
    if let Some(w) = app.get_webview_window("search") {
        w.navigate(url).map_err(|e| e.to_string())?;
        return Ok(());
    }
    let handle = app.clone();
    let w = WebviewWindowBuilder::new(&app, "search", WebviewUrl::External(url))
        .title("Meta — Image search")
        .inner_size(1100.0, 800.0)
        .visible(false)
        .initialization_script(SEARCH_SCRIPT)
        .on_page_load(|w, payload| {
            // Google sometimes asks for a CAPTCHA / consent before showing results.
            if payload.event() == tauri::webview::PageLoadEvent::Finished {
                let url = payload.url();
                let host = url.host_str().unwrap_or("");
                let blocked = url.path().starts_with("/sorry") || host.starts_with("consent.");
                if blocked {
                    let _ = w.emit_to("main", "search-blocked", ());
                }
            }
        })
        .on_document_title_changed(move |_w, title| {
            if let Some(json) = title.strip_prefix("META::") {
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(json) {
                    let _ = handle.emit_to("main", "image-results", v);
                }
                // Results are in: tuck the page away again if the user had opened it.
                if let Some(w) = handle.get_webview_window("search") {
                    let _ = w.hide();
                }
                focus_main(&handle);
            }
        })
        .build()
        .map_err(|e| e.to_string())?;
    let w2 = w.clone();
    w.on_window_event(move |e| {
        if let WindowEvent::CloseRequested { api, .. } = e {
            api.prevent_close();
            let _ = w2.hide();
        }
    });
    Ok(())
}

#[tauri::command]
async fn show_search_window(app: AppHandle) -> Result<(), String> {
    let w = app.get_webview_window("search").ok_or("Run a search first.")?;
    w.show().map_err(|e| e.to_string())?;
    w.set_focus().map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
async fn flush(app: AppHandle) -> Result<(), String> {
    save_now(&app)
}

// ---------------------------------------------------------------- app

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let startup = std::env::args().skip(1).find(|a| is_nml(a));

    let app = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, argv, _cwd| {
            focus_main(app);
            if let Some(path) = argv.iter().skip(1).find(|a| is_nml(a)) {
                let _ = app.emit_to("main", "open-file", path.clone());
            }
        }))
        .plugin(tauri_plugin_dialog::init())
        .manage(AppState {
            open: Mutex::new(None),
            save_lock: Mutex::new(()),
            save_tx: Mutex::new(None),
            art_undo: Mutex::new(None),
            startup_file: Mutex::new(startup),
        })
        .setup(|app| {
            let handle = app.handle().clone();
            let state = app.state::<AppState>();
            *state.save_tx.lock().unwrap() = Some(start_saver(handle.clone()));

            // Drag & drop of .nml files onto the main window.
            if let Some(main) = app.get_webview_window("main") {
                let h = handle.clone();
                main.on_window_event(move |e| match e {
                    WindowEvent::DragDrop(tauri::DragDropEvent::Drop { paths, .. }) => {
                        if let Some(p) = paths.iter().find(|p| is_nml(&p.to_string_lossy())) {
                            let _ = h.emit_to("main", "open-file", p.to_string_lossy().into_owned());
                        } else {
                            let _ = h.emit_to("main", "drop-rejected", ());
                        }
                    }
                    WindowEvent::Destroyed => h.exit(0),
                    _ => {}
                });
            }

            // Splash screen for 5 seconds, then reveal the main window.
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(SPLASH_MS));
                let h = handle.clone();
                let _ = handle.run_on_main_thread(move || focus_main(&h));
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            initial_file,
            pick_collection,
            open_collection,
            get_tree,
            get_tracks,
            get_details,
            update_track,
            remove_from_playlist,
            move_track,
            undo,
            redo,
            history,
            read_art,
            write_art,
            undo_art,
            fetch_image,
            search_images,
            show_search_window,
            flush
        ])
        .build(tauri::generate_context!())
        .expect("error while building Meta");

    app.run(|handle, event| {
        if let RunEvent::Exit = event {
            let _ = save_now(handle);
        }
    });
}
