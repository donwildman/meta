//! Traktor NML collection model built on the lossless XML tree.

use crate::xml::{Document, Element, Node};
use serde::Serialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Serialize, Clone)]
pub struct TreeNode {
    pub id: String,
    pub name: String,
    /// "folder" | "playlist" | "smartlist"
    pub kind: &'static str,
    pub count: usize,
    pub children: Vec<TreeNode>,
}

#[derive(Serialize, Clone)]
pub struct TrackRow {
    pub key: String,
    pub artist: String,
    pub title: String,
    /// The playlist references a track that is not in the collection.
    pub missing: bool,
}

#[derive(Serialize)]
pub struct TrackDetails {
    pub key: String,
    pub fields: HashMap<&'static str, String>,
    pub rating: u8,
    pub bpm: String,
    pub musical_key: String,
    pub duration: String,
    pub bitrate: String,
    pub file_path: String,
    pub file_exists: bool,
    pub is_mp3: bool,
}

/// Editable text fields: (id, element, attribute). Element "" is the ENTRY itself.
pub const FIELDS: &[(&str, &str, &str)] = &[
    ("title", "", "TITLE"),
    ("artist", "", "ARTIST"),
    ("album", "ALBUM", "TITLE"),
    ("track", "ALBUM", "TRACK"),
    ("remixer", "INFO", "REMIXER"),
    ("producer", "INFO", "PRODUCER"),
    ("genre", "INFO", "GENRE"),
    ("label", "INFO", "LABEL"),
    ("mix", "INFO", "MIX"),
    ("release", "INFO", "RELEASE_DATE"),
    ("comment", "INFO", "COMMENT"),
    ("comment2", "INFO", "RATING"),
    // Track colour: "1".."7" = Red, Orange, Yellow, Green, Blue, Violet, Magenta.
    ("color", "INFO", "COLOR"),
];

/// What an undo step restores.
#[derive(Clone)]
enum Target {
    /// Index of an ENTRY element within COLLECTION.children.
    Entry(usize),
    /// Playlist tree node id.
    Playlist(String),
}

struct UndoStep {
    target: Target,
    element: Element,
    label: String,
}

pub struct Collection {
    pub path: PathBuf,
    doc: Document,
    source_len: usize,
    /// Track key -> index in COLLECTION.children.
    index: HashMap<String, usize>,
    undo: Vec<UndoStep>,
    redo: Vec<UndoStep>,
}

const UNDO_LIMIT: usize = 200;

pub fn track_key(entry: &Element) -> Option<String> {
    let loc = entry.child("LOCATION")?;
    let file = loc.attr("FILE")?;
    Some(format!("{}{}{}", loc.attr_or_empty("VOLUME"), loc.attr_or_empty("DIR"), file))
}

/// Converts a Traktor key ("C:/:Users/:me/:song.mp3") into a filesystem path.
pub fn key_to_path(key: &str) -> PathBuf {
    let p = key.replace("/:", std::path::MAIN_SEPARATOR_STR);
    PathBuf::from(p)
}

fn format_duration(secs: &str) -> String {
    match secs.parse::<f64>() {
        Ok(s) if s > 0.0 => {
            let s = s.round() as u64;
            format!("{}:{:02}", s / 60, s % 60)
        }
        _ => String::new(),
    }
}

impl Collection {
    pub fn load(path: &Path) -> Result<Collection, String> {
        let bytes = std::fs::read(path).map_err(|e| format!("Could not read {}: {e}", path.display()))?;
        let text = String::from_utf8(bytes).map_err(|_| "The file is not valid UTF-8 text.".to_string())?;
        let doc = Document::parse(&text).map_err(|e| format!("This is not a valid NML file ({e})."))?;
        let mut c = Collection {
            path: path.to_path_buf(),
            source_len: text.len(),
            doc,
            index: HashMap::new(),
            undo: Vec::new(),
            redo: Vec::new(),
        };
        if c.doc.root("NML").is_none() {
            return Err("This file is not a Traktor collection (no <NML> root).".into());
        }
        if c.collection().is_none() {
            return Err("This file has no <COLLECTION> section.".into());
        }
        c.reindex();
        Ok(c)
    }

    pub fn serialize(&self) -> String {
        self.doc.write(self.source_len + 4096)
    }

    fn nml(&self) -> &Element {
        self.doc.root("NML").expect("validated on load")
    }

    fn nml_mut(&mut self) -> &mut Element {
        self.doc.root_mut("NML").expect("validated on load")
    }

    fn collection(&self) -> Option<&Element> {
        self.doc.root("NML")?.child("COLLECTION")
    }

    fn collection_mut(&mut self) -> &mut Element {
        self.nml_mut().child_mut("COLLECTION").expect("validated on load")
    }

    fn reindex(&mut self) {
        let mut index = HashMap::new();
        if let Some(coll) = self.collection() {
            for (i, n) in coll.children.iter().enumerate() {
                if let Node::Element(e) = n {
                    if e.name == "ENTRY" {
                        if let Some(k) = track_key(e) {
                            index.entry(k).or_insert(i);
                        }
                    }
                }
            }
        }
        self.index = index;
    }

    pub fn track_count(&self) -> usize {
        self.index.len()
    }

    fn entry(&self, key: &str) -> Option<&Element> {
        let i = *self.index.get(key)?;
        match self.collection()?.children.get(i)? {
            Node::Element(e) => Some(e),
            _ => None,
        }
    }

    fn row_for_key(&self, key: &str) -> TrackRow {
        match self.entry(key) {
            Some(e) => TrackRow {
                key: key.to_string(),
                artist: e.attr_or_empty("ARTIST"),
                title: e.attr_or_empty("TITLE"),
                missing: false,
            },
            None => {
                let file = key.rsplit("/:").next().unwrap_or(key).to_string();
                TrackRow { key: key.to_string(), artist: String::new(), title: file, missing: true }
            }
        }
    }

    // ---------- Playlist tree ----------

    fn playlists_root(&self) -> Option<&Element> {
        self.nml().child("PLAYLISTS")?.child("NODE")
    }

    pub fn tree(&self) -> Vec<TreeNode> {
        let Some(root) = self.playlists_root() else { return Vec::new() };
        let Some(sub) = root.child("SUBNODES") else { return Vec::new() };
        let root_idx = self.nml().child("PLAYLISTS").and_then(|p| p.child_index("NODE")).unwrap_or(0);
        let sub_idx = root.child_index("SUBNODES").unwrap_or(0);
        build_children(sub, &format!("{root_idx}.{sub_idx}"))
    }

    /// Resolves a node id ("i.j.k...", indices into children starting at PLAYLISTS).
    fn node(&self, id: &str) -> Option<&Element> {
        let mut el = self.nml().child("PLAYLISTS")?;
        for part in id.split('.') {
            let i: usize = part.parse().ok()?;
            el = match el.children.get(i)? {
                Node::Element(e) => e,
                _ => return None,
            };
        }
        Some(el)
    }

    fn node_mut(&mut self, id: &str) -> Option<&mut Element> {
        let mut el = self.nml_mut().child_mut("PLAYLISTS")?;
        for part in id.split('.') {
            let i: usize = part.parse().ok()?;
            el = match el.children.get_mut(i)? {
                Node::Element(e) => e,
                _ => return None,
            };
        }
        Some(el)
    }

    fn playlist_el(&self, id: &str) -> Result<&Element, String> {
        let node = self.node(id).ok_or("Playlist not found.")?;
        if node.attr("TYPE").as_deref() != Some("PLAYLIST") {
            return Err("Only regular playlists can be edited.".into());
        }
        node.child("PLAYLIST").ok_or_else(|| "Playlist has no entries.".into())
    }

    fn playlist_keys(pl: &Element) -> Vec<String> {
        pl.elements()
            .filter(|e| e.name == "ENTRY")
            .map(|e| e.child("PRIMARYKEY").map(|k| k.attr_or_empty("KEY")).unwrap_or_default())
            .collect()
    }

    /// Tracks of a playlist in playlist order. An empty id means the whole collection.
    pub fn tracks(&self, id: &str) -> Result<Vec<TrackRow>, String> {
        if id.is_empty() {
            let coll = self.collection().ok_or("No collection.")?;
            return Ok(coll
                .elements()
                .filter(|e| e.name == "ENTRY")
                .filter_map(|e| {
                    Some(TrackRow {
                        key: track_key(e)?,
                        artist: e.attr_or_empty("ARTIST"),
                        title: e.attr_or_empty("TITLE"),
                        missing: false,
                    })
                })
                .collect());
        }
        let node = self.node(id).ok_or("Playlist not found.")?;
        match node.attr("TYPE").as_deref() {
            Some("PLAYLIST") => {}
            Some("SMARTLIST") => return Err("Smartlists are evaluated by Traktor and can't be listed here.".into()),
            _ => return Err("Select a playlist.".into()),
        }
        let Some(pl) = node.child("PLAYLIST") else { return Ok(Vec::new()) };
        Ok(Self::playlist_keys(pl).iter().map(|k| self.row_for_key(k)).collect())
    }

    // ---------- Playlist editing ----------

    fn push_undo(&mut self, step: UndoStep) {
        self.undo.push(step);
        if self.undo.len() > UNDO_LIMIT {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    /// Reorders/filters the ENTRY elements of a playlist while keeping the
    /// file's whitespace layout. `order` lists source indices in new order.
    fn rewrite_playlist(&mut self, id: &str, label: &str, f: impl FnOnce(usize) -> Result<Vec<usize>, String>) -> Result<(), String> {
        let before = self.playlist_el(id)?.clone();
        let node = self.node_mut(id).ok_or("Playlist not found.")?;
        let pl = node.child_mut("PLAYLIST").ok_or("Playlist has no entries.")?;

        let positions: Vec<usize> = pl
            .children
            .iter()
            .enumerate()
            .filter(|(_, n)| matches!(n, Node::Element(e) if e.name == "ENTRY"))
            .map(|(i, _)| i)
            .collect();
        let order = f(positions.len())?;
        if positions.is_empty() {
            return Ok(());
        }
        let first = positions[0];
        let last = *positions.last().unwrap();
        // Separator between consecutive entries (usually "\n" or nothing).
        let sep: Option<Node> = if positions.len() > 1 {
            pl.children[positions[0] + 1..positions[1]].iter().find(|n| matches!(n, Node::Raw(_))).cloned()
        } else {
            None
        };
        let tail: Vec<Node> = pl.children.drain(last + 1..).collect();
        let middle: Vec<Node> = pl.children.drain(first..).collect();
        let mut entries: Vec<Option<Node>> = Vec::with_capacity(positions.len());
        for p in &positions {
            entries.push(Some(middle[p - first].clone()));
        }
        let mut count = 0usize;
        for (n, src) in order.iter().enumerate() {
            if n > 0 {
                if let Some(s) = &sep {
                    pl.children.push(s.clone());
                }
            }
            if let Some(node) = entries.get_mut(*src).and_then(Option::take) {
                pl.children.push(node);
                count += 1;
            }
        }
        pl.children.extend(tail);
        pl.set_attr("ENTRIES", &count.to_string());
        self.push_undo(UndoStep { target: Target::Playlist(id.to_string()), element: before, label: label.to_string() });
        Ok(())
    }

    pub fn remove_from_playlist(&mut self, id: &str, index: usize) -> Result<(), String> {
        self.rewrite_playlist(id, "Remove from playlist", |len| {
            if index >= len {
                return Err("Track is no longer in this playlist.".into());
            }
            Ok((0..len).filter(|&i| i != index).collect())
        })
    }

    pub fn move_in_playlist(&mut self, id: &str, from: usize, to: usize) -> Result<(), String> {
        if from == to {
            return Ok(());
        }
        self.rewrite_playlist(id, "Move track", |len| {
            if from >= len || to >= len {
                return Err("Invalid position.".into());
            }
            let mut order: Vec<usize> = (0..len).collect();
            let item = order.remove(from);
            order.insert(to, item);
            Ok(order)
        })
    }

    // ---------- Track metadata ----------

    pub fn details(&self, key: &str) -> Result<TrackDetails, String> {
        let e = self.entry(key).ok_or("Track not found in the collection.")?;
        let mut fields = HashMap::new();
        for (id, el, attr) in FIELDS {
            let v = if el.is_empty() { e.attr_or_empty(attr) } else { e.child(el).map(|c| c.attr_or_empty(attr)).unwrap_or_default() };
            fields.insert(*id, v);
        }
        let info = e.child("INFO");
        let get = |name: &str| info.map(|i| i.attr_or_empty(name)).unwrap_or_default();
        let ranking: u32 = get("RANKING").parse().unwrap_or(0);
        let bpm = e.child("TEMPO").map(|t| t.attr_or_empty("BPM")).unwrap_or_default();
        let bpm = bpm.parse::<f64>().map(|b| format!("{:.2}", b).trim_end_matches('0').trim_end_matches('.').to_string()).unwrap_or(bpm);
        let bitrate = get("BITRATE").parse::<u64>().map(|b| format!("{} kbps", b / 1000)).unwrap_or_default();
        let path = key_to_path(key);
        let is_mp3 = path.extension().map(|x| x.eq_ignore_ascii_case("mp3")).unwrap_or(false);
        Ok(TrackDetails {
            key: key.to_string(),
            fields,
            rating: (ranking.min(255) / 51) as u8,
            bpm,
            musical_key: get("KEY"),
            duration: format_duration(&get("PLAYTIME")),
            bitrate,
            file_exists: path.is_file(),
            file_path: path.to_string_lossy().into_owned(),
            is_mp3,
        })
    }

    fn entry_index(&self, key: &str) -> Result<usize, String> {
        self.index.get(key).copied().ok_or_else(|| "Track not found in the collection.".into())
    }

    fn entry_mut_at(&mut self, i: usize) -> &mut Element {
        match &mut self.collection_mut().children[i] {
            Node::Element(e) => e,
            _ => unreachable!("index points at an element"),
        }
    }

    /// Applies field edits. Returns the updated row and whether anything changed.
    pub fn update_track(&mut self, key: &str, changes: &HashMap<String, String>) -> Result<(TrackRow, bool), String> {
        let i = self.entry_index(key)?;
        let before = self.entry_mut_at(i).clone();
        let e = self.entry_mut_at(i);
        let mut changed = false;
        // Apply in a fixed order so the written attribute order is deterministic.
        if let Some(bad) = changes.keys().find(|k| *k != "rating" && !FIELDS.iter().any(|(id, _, _)| id == k)) {
            return Err(format!("Unknown field `{bad}`."));
        }
        let ordered = FIELDS.iter().map(|(id, _, _)| *id).chain(std::iter::once("rating"));
        for (field, value) in ordered.filter_map(|f| changes.get(f).map(|v| (f, v))) {
            let value: String = value.chars().filter(|c| !c.is_control()).collect::<String>().trim().to_string();
            if field == "rating" {
                let stars: u32 = value.parse().unwrap_or(0).min(5);
                let info = get_or_create_child(e, "INFO");
                let v = if stars == 0 { String::new() } else { (stars * 51).to_string() };
                if info.attr_or_empty("RANKING") != v {
                    info.set_attr("RANKING", &v);
                    changed = true;
                }
                continue;
            }
            let Some((_, el, attr)) = FIELDS.iter().find(|(id, _, _)| *id == field) else { continue };
            if field == "color" && !matches!(value.as_str(), "" | "1" | "2" | "3" | "4" | "5" | "6" | "7") {
                return Err("Invalid track colour.".into());
            }
            let target = if el.is_empty() { &mut *e } else { get_or_create_child(e, el) };
            if target.attr_or_empty(attr) != value {
                target.set_attr(attr, &value);
                changed = true;
            }
        }
        if changed {
            touch_modified(e);
            self.push_undo(UndoStep { target: Target::Entry(i), element: before, label: "Edit metadata".into() });
        }
        Ok((self.row_for_key(key), changed))
    }

    /// Forget Traktor's cached cover so it does not show stale art.
    pub fn clear_cover_cache(&mut self, key: &str) -> Result<bool, String> {
        let i = self.entry_index(key)?;
        let e = self.entry_mut_at(i);
        if let Some(info) = e.child_mut("INFO") {
            if info.attr("COVERARTID").is_some() {
                info.set_attr("COVERARTID", "");
                return Ok(true);
            }
        }
        Ok(false)
    }

    // ---------- Undo / redo ----------

    fn swap(&mut self, step: UndoStep) -> Result<UndoStep, String> {
        let current = match &step.target {
            Target::Entry(i) => {
                let slot = self.entry_mut_at(*i);
                std::mem::replace(slot, step.element)
            }
            Target::Playlist(id) => {
                let node = self.node_mut(id).ok_or("Playlist not found.")?;
                let pl = node.child_mut("PLAYLIST").ok_or("Playlist not found.")?;
                std::mem::replace(pl, step.element)
            }
        };
        Ok(UndoStep { target: step.target, element: current, label: step.label })
    }

    pub fn history(&self) -> (bool, bool) {
        (!self.undo.is_empty(), !self.redo.is_empty())
    }

    pub fn undo(&mut self) -> Result<Option<String>, String> {
        let Some(step) = self.undo.pop() else { return Ok(None) };
        let label = step.label.clone();
        let inverse = self.swap(step)?;
        self.redo.push(inverse);
        Ok(Some(label))
    }

    pub fn redo(&mut self) -> Result<Option<String>, String> {
        let Some(step) = self.redo.pop() else { return Ok(None) };
        let label = step.label.clone();
        let inverse = self.swap(step)?;
        self.undo.push(inverse);
        Ok(Some(label))
    }
}

fn build_children(sub: &Element, prefix: &str) -> Vec<TreeNode> {
    let mut out = Vec::new();
    for (i, n) in sub.children.iter().enumerate() {
        let Node::Element(node) = n else { continue };
        if node.name != "NODE" {
            continue;
        }
        let id = format!("{prefix}.{i}");
        let name = node.attr_or_empty("NAME");
        match node.attr("TYPE").as_deref() {
            Some("FOLDER") => {
                let (children, count) = match (node.child_index("SUBNODES"), node.child("SUBNODES")) {
                    (Some(si), Some(s)) => {
                        let c = build_children(s, &format!("{id}.{si}"));
                        let n = c.len();
                        (c, n)
                    }
                    _ => (Vec::new(), 0),
                };
                out.push(TreeNode { id, name, kind: "folder", count, children });
            }
            Some("PLAYLIST") => {
                let count = node.child("PLAYLIST").map(|p| p.elements().filter(|e| e.name == "ENTRY").count()).unwrap_or(0);
                out.push(TreeNode { id, name, kind: "playlist", count, children: Vec::new() });
            }
            Some("SMARTLIST") => {
                out.push(TreeNode { id, name, kind: "smartlist", count: 0, children: Vec::new() });
            }
            _ => {}
        }
    }
    out
}

/// Gets a child element, creating it in Traktor's usual position if missing.
fn get_or_create_child<'a>(entry: &'a mut Element, name: &str) -> &'a mut Element {
    if entry.child_index(name).is_none() {
        let after: &[&str] = match name {
            "ALBUM" => &["LOCATION"],
            "INFO" => &["MODIFICATION_INFO", "ALBUM", "LOCATION"],
            _ => &[],
        };
        let pos = after
            .iter()
            .find_map(|a| entry.child_index(a))
            .map(|p| p + 1)
            .unwrap_or(0);
        // Reuse the whitespace style used between children, if any.
        let sep = entry.children.iter().find(|n| matches!(n, Node::Raw(s) if s.trim().is_empty())).cloned();
        entry.children.insert(pos, Node::Element(Element::new(name)));
        if let Some(s) = sep {
            entry.children.insert(pos + 1, s);
        }
    }
    entry.child_mut(name).expect("just ensured")
}

fn touch_modified(entry: &mut Element) {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let days = (now / 86_400) as i64;
    let secs = now % 86_400;
    let (y, m, d) = civil_from_days(days);
    entry.set_attr("MODIFIED_DATE", &format!("{y}/{m}/{d}"));
    entry.set_attr("MODIFIED_TIME", &secs.to_string());
}

/// Days since 1970-01-01 -> (year, month, day). (H. Hinnant's algorithm.)
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    pub const SAMPLE: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="no" ?>
<NML VERSION="19"><HEAD COMPANY="www.native-instruments.com" PROGRAM="Traktor"></HEAD>
<MUSICFOLDERS></MUSICFOLDERS>
<COLLECTION ENTRIES="3"><ENTRY MODIFIED_DATE="2024/1/2" MODIFIED_TIME="100" TITLE="One" ARTIST="Alpha"><LOCATION DIR="/:Music/:" FILE="one.mp3" VOLUME="C:" VOLUMEID="x"></LOCATION>
<ALBUM TRACK="1" TITLE="First"></ALBUM>
<MODIFICATION_INFO AUTHOR_TYPE="user"></MODIFICATION_INFO>
<INFO BITRATE="320000" GENRE="House" PLAYTIME="245" RANKING="153" COVERARTID="010/ABC"></INFO>
<TEMPO BPM="124.000000" BPM_QUALITY="100.000000"></TEMPO>
</ENTRY>
<ENTRY TITLE="Two &amp; Half" ARTIST="Beta"><LOCATION DIR="/:Music/:" FILE="two.mp3" VOLUME="C:"></LOCATION>
<MODIFICATION_INFO AUTHOR_TYPE="user"></MODIFICATION_INFO>
</ENTRY>
<ENTRY TITLE="Three" ARTIST="Gamma"><LOCATION DIR="/:Music/:" FILE="three.mp3" VOLUME="C:"></LOCATION>
</ENTRY>
</COLLECTION>
<SETS ENTRIES="0"></SETS>
<PLAYLISTS><NODE TYPE="FOLDER" NAME="$ROOT"><SUBNODES COUNT="2"><NODE TYPE="PLAYLIST" NAME="Warmup"><PLAYLIST ENTRIES="3" TYPE="LIST" UUID="u1"><ENTRY><PRIMARYKEY TYPE="TRACK" KEY="C:/:Music/:one.mp3"></PRIMARYKEY></ENTRY>
<ENTRY><PRIMARYKEY TYPE="TRACK" KEY="C:/:Music/:two.mp3"></PRIMARYKEY></ENTRY>
<ENTRY><PRIMARYKEY TYPE="TRACK" KEY="C:/:Music/:three.mp3"></PRIMARYKEY></ENTRY>
</PLAYLIST>
</NODE>
<NODE TYPE="FOLDER" NAME="Gigs"><SUBNODES COUNT="1"><NODE TYPE="PLAYLIST" NAME="Friday"><PLAYLIST ENTRIES="1" TYPE="LIST" UUID="u2"><ENTRY><PRIMARYKEY TYPE="TRACK" KEY="C:/:Music/:gone.mp3"></PRIMARYKEY></ENTRY>
</PLAYLIST>
</NODE>
</SUBNODES>
</NODE>
</SUBNODES>
</NODE>
</PLAYLISTS>
</NML>
"#;

    fn load_sample() -> Collection {
        let dir = std::env::temp_dir().join(format!("meta-test-{}-{:?}", std::process::id(), std::thread::current().id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("collection.nml");
        std::fs::write(&p, SAMPLE).unwrap();
        Collection::load(&p).unwrap()
    }

    #[test]
    fn roundtrip_unchanged() {
        let c = load_sample();
        assert_eq!(c.serialize(), SAMPLE);
        assert_eq!(c.track_count(), 3);
    }

    #[test]
    fn tree_and_tracks() {
        let c = load_sample();
        let t = c.tree();
        assert_eq!(t.len(), 2);
        assert_eq!(t[0].name, "Warmup");
        assert_eq!(t[0].count, 3);
        assert_eq!(t[1].kind, "folder");
        assert_eq!(t[1].children[0].name, "Friday");
        let rows = c.tracks(&t[0].id).unwrap();
        let names: Vec<_> = rows.iter().map(|r| format!("{} - {}", r.artist, r.title)).collect();
        assert_eq!(names, ["Alpha - One", "Beta - Two & Half", "Gamma - Three"]);
        let missing = c.tracks(&t[1].children[0].id).unwrap();
        assert!(missing[0].missing);
        assert_eq!(c.tracks("").unwrap().len(), 3);
    }

    #[test]
    fn remove_move_undo_redo() {
        let mut c = load_sample();
        let id = c.tree()[0].id.clone();
        c.move_in_playlist(&id, 0, 2).unwrap();
        let keys: Vec<_> = c.tracks(&id).unwrap().into_iter().map(|r| r.title).collect();
        assert_eq!(keys, ["Two & Half", "Three", "One"]);
        c.remove_from_playlist(&id, 1).unwrap();
        c.remove_from_playlist(&id, 1).unwrap();
        let keys: Vec<_> = c.tracks(&id).unwrap().into_iter().map(|r| r.title).collect();
        assert_eq!(keys, ["Two & Half"]);
        assert!(c.serialize().contains(r#"<PLAYLIST ENTRIES="1""#));
        // Collection itself untouched.
        assert_eq!(c.tracks("").unwrap().len(), 3);
        // Remove the last one too.
        c.remove_from_playlist(&id, 0).unwrap();
        assert!(c.tracks(&id).unwrap().is_empty());
        assert!(c.serialize().contains(r#"<PLAYLIST ENTRIES="0" TYPE="LIST" UUID="u1">
</PLAYLIST>"#));
        for _ in 0..4 {
            c.undo().unwrap();
        }
        assert_eq!(c.serialize(), SAMPLE);
        c.redo().unwrap();
        let keys: Vec<_> = c.tracks(&id).unwrap().into_iter().map(|r| r.title).collect();
        assert_eq!(keys, ["Two & Half", "Three", "One"]);
        // Reparse what we wrote.
        Document::parse(&c.serialize()).unwrap();
    }

    #[test]
    fn edit_metadata() {
        let mut c = load_sample();
        let k = "C:/:Music/:two.mp3";
        let mut ch = HashMap::new();
        ch.insert("title".to_string(), "Two \"Quoted\"".to_string());
        ch.insert("album".to_string(), "Second's".to_string());
        ch.insert("genre".to_string(), "Techno".to_string());
        ch.insert("rating".to_string(), "4".to_string());
        let (row, changed) = c.update_track(k, &ch).unwrap();
        assert!(changed);
        assert!(!c.update_track(k, &ch).unwrap().1);
        assert_eq!(row.title, "Two \"Quoted\"");
        let out = c.serialize();
        assert!(out.contains(r#"TITLE="Two &quot;Quoted&quot;""#));
        assert!(out.contains(r#"<ALBUM TITLE="Second&apos;s"></ALBUM>"#));
        assert!(out.contains(r#"GENRE="Techno" RANKING="204""#));
        let d = c.details(k).unwrap();
        assert_eq!(d.fields["album"], "Second's");
        assert_eq!(d.rating, 4);
        // Clearing removes the attribute.
        let mut ch = HashMap::new();
        ch.insert("genre".to_string(), "".to_string());
        c.update_track(k, &ch).unwrap();
        assert!(!c.serialize().contains("Techno"));
        // Details for the first track.
        let d1 = c.details("C:/:Music/:one.mp3").unwrap();
        assert_eq!(d1.bpm, "124");
        assert_eq!(d1.duration, "4:05");
        assert_eq!(d1.rating, 3);
        assert_eq!(d1.bitrate, "320 kbps");
        c.undo().unwrap();
        c.undo().unwrap();
        assert_eq!(c.serialize(), SAMPLE);
        let mut ch = HashMap::new();
        ch.insert("color".to_string(), "5".to_string());
        c.update_track(k, &ch).unwrap();
        assert_eq!(c.details(k).unwrap().fields["color"], "5");
        ch.insert("color".to_string(), "Blue".to_string());
        assert!(c.update_track(k, &ch).is_err());
        c.undo().unwrap();
        assert!(c.clear_cover_cache("C:/:Music/:one.mp3").unwrap());
        assert!(!c.serialize().contains("COVERARTID"));
    }

    /// Read-only check against a real collection:
    /// `META_TEST_NML=path cargo test --release real_collection -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn real_collection() {
        let Ok(path) = std::env::var("META_TEST_NML") else { return };
        let t = std::time::Instant::now();
        let c = Collection::load(Path::new(&path)).unwrap();
        let load = t.elapsed();
        let original = std::fs::read_to_string(&path).unwrap();
        let t = std::time::Instant::now();
        let out = c.serialize();
        let ser = t.elapsed();
        assert!(out == original, "round-trip must be byte-identical");
        fn walk(c: &Collection, nodes: &[TreeNode], n: &mut (usize, usize, usize)) {
            for node in nodes {
                if node.kind == "playlist" {
                    let rows = c.tracks(&node.id).unwrap();
                    n.0 += 1;
                    n.1 += rows.len();
                    n.2 += rows.iter().filter(|r| r.missing).count();
                }
                walk(c, &node.children, n);
            }
        }
        let t = std::time::Instant::now();
        let tree = c.tree();
        let mut n = (0, 0, 0);
        walk(&c, &tree, &mut n);
        let lists = t.elapsed();
        let all = c.tracks("").unwrap();
        let t = std::time::Instant::now();
        for r in &all {
            c.details(&r.key).unwrap();
        }
        println!(
            "{} bytes, {} tracks; load {:?}, serialize {:?}; {} playlists / {} entries ({} missing) in {:?}; details for all in {:?}",
            original.len(), c.track_count(), load, ser, n.0, n.1, n.2, lists, t.elapsed()
        );
    }

    #[test]
    fn dates() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(20_819), (2027, 1, 1));
    }

    #[test]
    fn key_path() {
        let p = key_to_path("C:/:Users/:me/:Music/:a.mp3");
        assert_eq!(p.to_string_lossy(), "C:\\Users\\me\\Music\\a.mp3");
    }
}
