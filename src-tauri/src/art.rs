//! Album art in MP3 files (ID3v2 APIC frames).

use id3::frame::{Picture, PictureType};
use id3::{Tag, TagLike, Version};
use std::path::{Path, PathBuf};

pub fn sniff_mime(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        Some("image/png")
    } else {
        None
    }
}

fn read_tag(path: &Path) -> Result<Option<Tag>, String> {
    id3::no_tag_ok(Tag::read_from_path(path)).map_err(|e| format!("Could not read tags: {e}"))
}

fn check_mp3(path: &Path) -> Result<(), String> {
    if !path.is_file() {
        return Err(format!("File not found: {}", path.display()));
    }
    let ok = path.extension().map(|x| x.eq_ignore_ascii_case("mp3")).unwrap_or(false);
    if !ok {
        return Err("Album art can only be written to MP3 files.".into());
    }
    Ok(())
}

/// Returns the front cover (or the first picture) embedded in the file.
pub fn read_cover(path: &Path) -> Result<Vec<u8>, String> {
    if !path.is_file() {
        return Ok(Vec::new());
    }
    let Some(tag) = read_tag(path)? else { return Ok(Vec::new()) };
    let pic = tag
        .pictures()
        .find(|p| p.picture_type == PictureType::CoverFront)
        .or_else(|| tag.pictures().next());
    Ok(pic.map(|p| p.data.clone()).unwrap_or_default())
}

/// Replaces all embedded pictures with `image` as the front cover.
/// Returns the pictures that were there before (for undo).
pub fn write_cover(path: &Path, image: &[u8]) -> Result<Vec<Picture>, String> {
    let mime = sniff_mime(image).ok_or("Unsupported image format (JPEG or PNG required).")?;
    let pictures = vec![Picture {
        mime_type: mime.to_string(),
        picture_type: PictureType::CoverFront,
        description: String::new(),
        data: image.to_vec(),
    }];
    replace_pictures(path, pictures)
}

/// Writes exactly `pictures` into the file's tag, returning the previous ones.
pub fn replace_pictures(path: &Path, pictures: Vec<Picture>) -> Result<Vec<Picture>, String> {
    check_mp3(path)?;
    let mut tag = read_tag(path)?.unwrap_or_default();
    let previous: Vec<Picture> = tag.pictures().cloned().collect();
    let version = match tag.version() {
        Version::Id3v24 => Version::Id3v24,
        _ => Version::Id3v23,
    };
    tag.remove_all_pictures();
    for p in pictures {
        tag.add_frame(p);
    }

    // Write to a temporary copy, then swap it in, so a failure can never leave
    // a half-written audio file behind.
    let tmp = temp_path(path);
    std::fs::copy(path, &tmp).map_err(|e| format!("Could not prepare the file for writing: {e}"))?;
    let result = tag
        .write_to_path(&tmp, version)
        .map_err(|e| format!("Could not write album art: {e}"))
        .and_then(|_| replace_file(&tmp, path).map_err(|e| format!("Could not replace the file (is it open in another program?): {e}")));
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result.map(|_| previous)
}

/// Renames `from` over `to`, retrying briefly: on Windows, antivirus scanners and
/// the search indexer often hold a freshly written file open for a moment.
pub fn replace_file(from: &Path, to: &Path) -> std::io::Result<()> {
    let mut attempt = 0;
    loop {
        match std::fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(e) => {
                // 5 = access denied, 32 = sharing violation.
                let transient = matches!(e.raw_os_error(), Some(5) | Some(32));
                if !transient || attempt >= 20 {
                    return Err(e);
                }
                attempt += 1;
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        }
    }
}

fn temp_path(path: &Path) -> PathBuf {
    let mut name = path.file_name().map(|n| n.to_os_string()).unwrap_or_default();
    name.push(".meta-tmp");
    path.with_file_name(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Minimal MPEG-1 Layer III frame header + padding, enough to be "audio".
    fn fake_mp3() -> Vec<u8> {
        let mut v = vec![0xFF, 0xFB, 0x90, 0x64];
        v.resize(4096, 0);
        v
    }

    #[test]
    fn write_read_restore() {
        let dir = std::env::temp_dir().join(format!("meta-art-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("t.mp3");
        let audio = fake_mp3();
        std::fs::write(&p, &audio).unwrap();
        assert!(read_cover(&p).unwrap().is_empty());

        let jpeg = [0xFF, 0xD8, 0xFF, 0xE0, 1, 2, 3, 4];
        let prev = write_cover(&p, &jpeg).unwrap();
        assert!(prev.is_empty());
        assert_eq!(read_cover(&p).unwrap(), jpeg);
        // Audio data preserved at the end of the file.
        let bytes = std::fs::read(&p).unwrap();
        assert!(bytes.ends_with(&audio));

        let png = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 9, 9];
        let prev = write_cover(&p, &png).unwrap();
        assert_eq!(prev[0].data, jpeg);
        assert_eq!(read_cover(&p).unwrap(), png);
        replace_pictures(&p, prev).unwrap();
        assert_eq!(read_cover(&p).unwrap(), jpeg);

        assert!(write_cover(&p, b"GIF89a").is_err());
        assert!(!dir.join("t.mp3.meta-tmp").exists());
        std::fs::remove_dir_all(&dir).ok();
    }
}
