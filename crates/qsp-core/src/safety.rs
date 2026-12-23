use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};
use uuid::Uuid;
use walkdir::WalkDir;

use crate::error::{QspError, Result};

pub const PARTIAL_PREFIX: &str = ".qsp-";
pub const PARTIAL_EXTENSION: &str = "part";

#[derive(Debug, Clone)]
pub struct StagedFile {
    pub path: PathBuf,
    pub display_name: String,
    pub size: u64,
    pub mime_type: String,
}

#[derive(Debug, Clone, Default)]
pub struct SelectionSummary {
    pub files: Vec<StagedFile>,
    pub skipped_symlinks: usize,
    pub skipped_unreadable: usize,
    pub total_bytes: u64,
}

/// Expand a list of files and/or directories into staged regular files with safe relative names.
/// Supports unlimited file & folder batches with preserved directory structure.
pub fn expand_selection(roots: &[PathBuf]) -> Result<SelectionSummary> {
    let mut summary = SelectionSummary::default();
    let mut seen_paths: HashSet<PathBuf> = HashSet::new();

    for root in roots {
        let meta = match std::fs::symlink_metadata(root) {
            Ok(m) => m,
            Err(_) => {
                summary.skipped_unreadable += 1;
                continue;
            }
        };

        if meta.file_type().is_symlink() {
            summary.skipped_symlinks += 1;
            continue;
        }

        if meta.is_file() {
            let canonical = std::fs::canonicalize(root).unwrap_or_else(|_| root.clone());
            if !seen_paths.insert(canonical) {
                continue;
            }
            let name = root
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "file".to_string());
            let size = meta.len();
            let mime = mime_guess::from_path(root)
                .first_or_octet_stream()
                .essence_str()
                .to_string();
            summary.total_bytes = summary.total_bytes.saturating_add(size);
            summary.files.push(StagedFile {
                path: root.clone(),
                display_name: sanitize_outbound_name(&name),
                size,
                mime_type: mime,
            });
        } else if meta.is_dir() {
            let base_name = root
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "folder".to_string());

            for entry in WalkDir::new(root).follow_links(false) {
                let Ok(entry) = entry else {
                    summary.skipped_unreadable += 1;
                    continue;
                };
                if entry.file_type().is_symlink() {
                    summary.skipped_symlinks += 1;
                    continue;
                }
                if !entry.file_type().is_file() {
                    continue;
                }
                let path = entry.path().to_path_buf();
                let canonical = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
                if !seen_paths.insert(canonical) {
                    continue;
                }
                let Ok(m) = entry.metadata() else {
                    summary.skipped_unreadable += 1;
                    continue;
                };
                let rel = entry
                    .path()
                    .strip_prefix(root)
                    .unwrap_or(entry.path());
                let rel_display = format!(
                    "{}/{}",
                    base_name,
                    rel.components()
                        .filter_map(|c| match c {
                            Component::Normal(s) => Some(s.to_string_lossy().into_owned()),
                            _ => None,
                        })
                        .collect::<Vec<_>>()
                        .join("/")
                );
                let size = m.len();
                let mime = mime_guess::from_path(&path)
                    .first_or_octet_stream()
                    .essence_str()
                    .to_string();
                summary.total_bytes = summary.total_bytes.saturating_add(size);
                summary.files.push(StagedFile {
                    path,
                    display_name: sanitize_outbound_name(&rel_display),
                    size,
                    mime_type: mime,
                });
            }
        }
    }

    if summary.files.is_empty() {
        return Err(QspError::Invalid(
            "No readable files found in the selected items.".into(),
        ));
    }

    Ok(summary)
}

pub fn sanitize_outbound_name(name: &str) -> String {
    name.chars()
        .map(|c| match c {
            '\\' | '?' | '%' | '*' | ':' | '|' | '"' | '<' | '>' | '=' | '\0' => '_',
            other => other,
        })
        .collect()
}

fn is_windows_reserved_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name);
    let upper = stem.to_ascii_uppercase();
    matches!(
        upper.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM0"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT0"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

fn sanitize_component(raw: &str) -> Option<String> {
    let cleaned: String = raw
        .chars()
        .map(|c| match c {
            '?' | '%' | '*' | ':' | '|' | '"' | '<' | '>' | '=' => '_',
            c if (c as u32) < 0x20 || c as u32 == 0x7f => '_',
            other => other,
        })
        .collect();
    // Windows silently strips trailing dots and spaces, so the file would not be found under the
    // name we think it has. Shortening can expose new ones, hence the second trim.
    let shortened = truncate_component(trim_name(&cleaned), MAX_COMPONENT_BYTES);
    let name = trim_name(&shortened);
    if name.is_empty() {
        None
    } else if is_windows_reserved_name(name) {
        Some(format!("_{name}"))
    } else {
        Some(name.to_string())
    }
}

fn trim_name(name: &str) -> &str {
    name.trim().trim_end_matches(['.', ' '])
}

const MAX_COMPONENT_BYTES: usize = 200;
const MAX_PATH_COMPONENTS: usize = 32;

/// Truncate to at most `max` bytes on a char boundary, keeping a (short) extension.
fn truncate_component(name: &str, max: usize) -> String {
    if name.len() <= max {
        return name.to_string();
    }
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 && name.len() - i <= 16 => (&name[..i], &name[i..]),
        _ => (name, ""),
    };
    let mut end = max.saturating_sub(ext.len()).min(stem.len());
    while end > 0 && !stem.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}{}", &stem[..end], ext)
}

fn fold_key(p: &Path) -> String {
    p.to_string_lossy().to_lowercase()
}

fn is_taken(candidate: &Path, reserved: &HashSet<PathBuf>) -> bool {
    if candidate.exists() || reserved.contains(candidate) {
        return true;
    }
    // APFS/HFS+ are usually case-insensitive: compare case-folded.
    let key = fold_key(candidate);
    reserved.iter().any(|r| fold_key(r) == key)
}

/// What kind of file this is, going by its extension.
pub fn media_kind(path: &Path) -> &'static str {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase());
    match ext.as_deref() {
        Some(
            "jpg" | "jpeg" | "png" | "heic" | "heif" | "webp" | "gif" | "bmp" | "tif" | "tiff"
            | "avif" | "dng" | "raw" | "cr2" | "nef" | "arw",
        ) => "photo",
        Some("mp4" | "mov" | "m4v" | "mkv" | "webm" | "avi" | "3gp") => "video",
        Some("mp3" | "m4a" | "wav" | "flac" | "aac" | "ogg" | "opus") => "audio",
        Some("pdf") => "pdf",
        Some("zip" | "tar" | "gz" | "bz2" | "xz" | "7z" | "rar" | "dmg") => "archive",
        _ => "file",
    }
}

/// Optional sorting of received files into folders inside the download folder.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ReceiveRules {
    /// Photos, videos, audio and documents each get their own folder.
    pub sort_by_type: bool,
    /// Each trusted device gets a folder with its name.
    pub trusted_device_folders: bool,
}

impl ReceiveRules {
    /// The folder a received file belongs in: `root`, or a folder below it. `trusted_device` is
    /// the sender's name if it is trusted. `in_folder` says the file is part of a sent folder,
    /// which stays together instead of being sorted by type.
    pub fn directory_for(
        &self,
        root: &Path,
        name: &str,
        in_folder: bool,
        trusted_device: Option<&str>,
    ) -> PathBuf {
        let mut dir = root.to_path_buf();
        if let Some(device) = trusted_device.filter(|_| self.trusted_device_folders) {
            // The sender picks its own name, so it must stay a single folder name.
            if let Some(folder) = safe_folder_name(device) {
                enter_folder(&mut dir, &folder);
            }
        }
        if self.sort_by_type && !in_folder {
            if let Some(folder) = type_folder(name) {
                enter_folder(&mut dir, folder);
            }
        }
        dir
    }
}

/// Turn a device name into a single folder name. `None` if nothing usable is left.
pub fn safe_folder_name(name: &str) -> Option<String> {
    sanitize_component(&name.replace(['/', '\\'], "_"))
}

/// Step into a rule folder, unless something else already has that name (a file, or a link we
/// would refuse to follow). Then the file is saved one level up rather than not at all.
fn enter_folder(dir: &mut PathBuf, folder: &str) {
    let next = dir.join(folder);
    match std::fs::symlink_metadata(&next) {
        Ok(meta) if !meta.is_dir() => {}
        _ => *dir = next,
    }
}

fn type_folder(name: &str) -> Option<&'static str> {
    let path = Path::new(name);
    match media_kind(path) {
        "photo" => return Some("Photos"),
        "video" => return Some("Videos"),
        "audio" => return Some("Audio"),
        "pdf" => return Some("Documents"),
        _ => {}
    }
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    matches!(
        ext.as_str(),
        "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "odt" | "ods" | "odp" | "rtf" | "txt"
            | "md" | "csv" | "epub" | "pages" | "numbers" | "key"
    )
    .then_some("Documents")
}

/// Sanitize a sender-provided relative path (supporting folders) and prevent traversal outside `download_root`.
/// Also deduplicates collisions against existing files on disk and `reserved` paths in the same transfer.
pub fn safe_destination_path(
    raw_name: &str,
    download_root: &Path,
    reserved: &HashSet<PathBuf>,
) -> PathBuf {
    let mut parts: Vec<String> = raw_name
        .split(['/', '\\'])
        .filter_map(sanitize_component)
        .collect();
    if parts.len() > MAX_PATH_COMPONENTS {
        parts.drain(..parts.len() - MAX_PATH_COMPONENTS);
    }

    let mut target_dir = download_root.to_path_buf();
    let file_name = if parts.is_empty() {
        "Unnamed file".to_string()
    } else {
        for dir_part in &parts[..parts.len() - 1] {
            target_dir.push(dir_part);
        }
        parts[parts.len() - 1].clone()
    };

    let initial = target_dir.join(&file_name);
    if !is_taken(&initial, reserved) {
        return initial;
    }

    let path_obj = Path::new(&file_name);
    let stem = path_obj
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| file_name.clone());
    let ext = path_obj
        .extension()
        .map(|e| e.to_string_lossy().into_owned());

    let mut counter = 1u32;
    loop {
        let candidate_name = match &ext {
            Some(e) if !e.is_empty() => format!("{stem} ({counter}).{e}"),
            _ => format!("{stem} ({counter})"),
        };
        let candidate = target_dir.join(candidate_name);
        if !is_taken(&candidate, reserved) {
            return candidate;
        }
        counter += 1;
    }
}

pub fn temporary_part_path(destination: &Path) -> PathBuf {
    let parent = destination
        .parent()
        .unwrap_or_else(|| Path::new("."));
    parent.join(format!("{PARTIAL_PREFIX}{}.{PARTIAL_EXTENSION}", Uuid::new_v4()))
}

/// A path as users and other apps expect it: on Windows, canonicalized paths carry a `\\?\`
/// prefix that Explorer, the clipboard and the shell do not accept.
pub fn normalize_for_prefix(p: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        if let Some(s) = p.to_str() {
            if let Some(stripped) = s.strip_prefix(r"\\?\UNC\") {
                return PathBuf::from(format!(r"\\{stripped}"));
            }
            if let Some(stripped) = s.strip_prefix(r"\\?\") {
                return PathBuf::from(stripped);
            }
        }
    }
    p.to_path_buf()
}

pub fn verify_inside_root(candidate_parent: &Path, download_root: &Path) -> Result<()> {
    let root_canon = normalize_for_prefix(
        &std::fs::canonicalize(download_root).unwrap_or_else(|_| download_root.to_path_buf()),
    );
    let parent_canon = normalize_for_prefix(&std::fs::canonicalize(candidate_parent)?);
    if parent_canon == root_canon || parent_canon.starts_with(&root_canon) {
        Ok(())
    } else {
        Err(QspError::Protocol(
            "Destination path escaped download directory".into(),
        ))
    }
}

/// Create `parent` (which must lie under `download_root`) one component at a time,
/// refusing to traverse any symlink, so a hostile sender cannot create directories
/// outside the download folder through a pre-existing symlinked subdirectory.
pub fn create_dirs_inside_root(parent: &Path, download_root: &Path) -> Result<()> {
    let parent_norm = normalize_for_prefix(parent);
    let root_norm = normalize_for_prefix(download_root);
    let rel = parent_norm.strip_prefix(&root_norm).map_err(|_| {
        QspError::Protocol("Destination path escaped download directory".into())
    })?;
    let mut cur = download_root.to_path_buf();
    for comp in rel.components() {
        match comp {
            Component::Normal(c) => cur.push(c),
            _ => {
                return Err(QspError::Protocol(
                    "Destination path escaped download directory".into(),
                ))
            }
        }
        match std::fs::symlink_metadata(&cur) {
            Ok(md) if md.file_type().is_symlink() => {
                return Err(QspError::Protocol(
                    "Destination path contains a symlink".into(),
                ))
            }
            Ok(md) if md.is_dir() => {}
            Ok(_) => {
                return Err(QspError::Protocol(
                    "Destination path component is not a directory".into(),
                ))
            }
            Err(_) => std::fs::create_dir(&cur)?,
        }
    }
    verify_inside_root(parent, download_root)
}

/// Move `temp` to `dest` without ever replacing an existing file. If `dest` appeared in the
/// meantime, picks a new non-colliding name. Returns the final path.
pub fn commit_no_replace(temp: &Path, dest: &Path, download_root: &Path) -> std::io::Result<PathBuf> {
    let mut target = dest.to_path_buf();
    for _ in 0..64 {
        match std::fs::hard_link(temp, &target) {
            Ok(()) => {
                let _ = std::fs::remove_file(temp);
                return Ok(target);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                let rel = target
                    .strip_prefix(download_root)
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_else(|_| target.file_name().unwrap_or_default().to_string_lossy().into_owned());
                target = safe_destination_path(&rel, download_root, &HashSet::new());
            }
            Err(_) => {
                // Hard links unsupported on this filesystem: best-effort rename.
                if target.exists() {
                    let rel = target
                        .strip_prefix(download_root)
                        .map(|p| p.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    target = safe_destination_path(&rel, download_root, &HashSet::new());
                }
                std::fs::rename(temp, &target)?;
                return Ok(target);
            }
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        "could not find a free destination name",
    ))
}

pub fn cleanup_abandoned_partials(download_root: &Path) {
    if !download_root.exists() {
        return;
    }
    let mut walk = WalkDir::new(download_root).follow_links(false).into_iter();
    while let Some(entry) = walk.next() {
        let Ok(entry) = entry else { continue };
        let name = entry.file_name().to_string_lossy();
        if entry.file_type().is_dir() {
            // An interrupted USB folder pull. Only the exact names we generate are removed.
            let ours = name
                .strip_prefix(PARTIAL_PREFIX)
                .and_then(|n| n.strip_suffix(".part"))
                .is_some_and(|id| Uuid::parse_str(id).is_ok());
            if ours && entry.depth() > 0 {
                let _ = std::fs::remove_dir_all(entry.path());
                walk.skip_current_dir();
            }
            continue;
        }
        if !entry.file_type().is_file() {
            continue;
        }
        if name.starts_with(PARTIAL_PREFIX) && name.ends_with(PARTIAL_EXTENSION) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

pub fn available_disk_bytes(dir: &Path) -> Option<u64> {
    #[cfg(unix)]
    {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;
        let check_dir = if dir.exists() {
            dir.to_path_buf()
        } else {
            dir.parent().map(Path::to_path_buf)?
        };
        let c_path = CString::new(check_dir.as_os_str().as_bytes()).ok()?;
        let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
        let rc = unsafe { libc::statvfs(c_path.as_ptr(), &mut stat) };
        if rc == 0 {
            Some((stat.f_bavail as u64).saturating_mul(stat.f_frsize as u64))
        } else {
            None
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
        let check_dir = dir.ancestors().find(|a| a.exists())?.to_path_buf();
        let wide: Vec<u16> = check_dir
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let mut free_bytes: u64 = 0;
        let ok = unsafe {
            GetDiskFreeSpaceExW(
                wide.as_ptr(),
                &mut free_bytes,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        if ok != 0 {
            Some(free_bytes)
        } else {
            None
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = dir;
        None
    }
}

pub fn has_enough_disk_space(dir: &Path, required_bytes: u64) -> bool {
    match available_disk_bytes(dir) {
        Some(avail) => avail >= required_bytes,
        None => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn receive_rules_pick_a_folder_inside_the_root() {
        let root = std::env::temp_dir().join(format!("qsp-rules-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let all = ReceiveRules { sort_by_type: true, trusted_device_folders: true };
        let dir = |rules: ReceiveRules, name: &str, in_folder, device| {
            rules
                .directory_for(&root, name, in_folder, device)
                .strip_prefix(&root)
                .expect("stays inside the root")
                .to_path_buf()
        };

        assert_eq!(dir(ReceiveRules::default(), "a.jpg", false, Some("Pixel")), Path::new(""));
        assert_eq!(dir(all, "a.HEIC", false, None), Path::new("Photos"));
        assert_eq!(dir(all, "a.mp4", false, Some("Pixel")), Path::new("Pixel/Videos"));
        assert_eq!(dir(all, "a.docx", false, None), Path::new("Documents"));
        assert_eq!(dir(all, "a.zip", false, None), Path::new(""));
        assert_eq!(dir(all, "a.jpg", true, None), Path::new(""));
        assert_eq!(dir(all, "a.zip", false, Some("../../etc")), Path::new(".._.._etc"));
        assert_eq!(dir(all, "a.zip", false, Some("..")), Path::new(""));

        // A file is in the way: save next to it instead of failing.
        std::fs::write(root.join("Photos"), b"x").unwrap();
        assert_eq!(dir(all, "a.jpg", false, None), Path::new(""));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn sanitize_guards_windows_reserved_names_and_trailing_chars() {
        assert_eq!(sanitize_component("CON").as_deref(), Some("_CON"));
        assert_eq!(sanitize_component("nul.txt").as_deref(), Some("_nul.txt"));
        assert_eq!(sanitize_component("Com1.log").as_deref(), Some("_Com1.log"));
        assert_eq!(sanitize_component("lpt9").as_deref(), Some("_lpt9"));
        assert_eq!(
            sanitize_component("report.txt... ").as_deref(),
            Some("report.txt")
        );
        assert_eq!(sanitize_component("foo. ").as_deref(), Some("foo"));
        assert_eq!(sanitize_component("...   "), None);
        assert_eq!(sanitize_component("CONSOLE.txt").as_deref(), Some("CONSOLE.txt"));
    }

    #[test]
    fn shortened_names_match_what_ends_up_on_disk() {
        let root = std::env::temp_dir().join(format!("qsp-long-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        // The cut at 200 bytes lands right after a space, a dot, or both.
        for tail in [" tail words", ". tail words", " . tail"] {
            let long = format!("{}{tail}", "a".repeat(MAX_COMPONENT_BYTES - 1));
            let name = sanitize_component(&long).unwrap();
            assert!(name.len() <= MAX_COMPONENT_BYTES && !name.ends_with([' ', '.']), "{name:?}");

            let dest = safe_destination_path(&format!("{long}/inner.txt"), &root, &HashSet::new());
            create_dirs_inside_root(dest.parent().unwrap(), &root).unwrap();
            let temp = temporary_part_path(&dest);
            std::fs::write(&temp, b"x").unwrap();
            let saved = commit_no_replace(&temp, &dest, &root).unwrap();
            let folder = std::fs::read_dir(&root).unwrap().next().unwrap().unwrap().path();
            assert_eq!(saved, folder.join("inner.txt"));
            std::fs::remove_dir_all(&folder).unwrap();
        }
        // Shortening must not uncover a reserved name or leave nothing but dots.
        let reserved = format!("CON{}x", " ".repeat(MAX_COMPONENT_BYTES));
        assert_eq!(sanitize_component(&reserved).as_deref(), Some("_CON"));
        assert_eq!(sanitize_component(&format!("{}{}", ".".repeat(300), "x".repeat(20))), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn safe_destination_path_deduplicates_reserved_and_trailing_dot_collisions() {
        let root = Path::new("/tmp/qsp-test-nonexistent-root");
        let mut reserved = HashSet::new();
        let first = safe_destination_path("CON.txt", root, &reserved);
        assert_eq!(first, root.join("_CON.txt"));
        reserved.insert(first);
        let second = safe_destination_path("con.txt... ", root, &reserved);
        assert_eq!(second, root.join("_con (1).txt"));
    }
}
