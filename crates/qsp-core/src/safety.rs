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
    // Windows silently strips trailing dots and spaces, which breaks collision checks.
    let trimmed = cleaned.trim().trim_end_matches(['.', ' ']);
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
        None
    } else {
        let guarded = if is_windows_reserved_name(trimmed) {
            format!("_{trimmed}")
        } else {
            trimmed.to_string()
        };
        Some(truncate_component(&guarded, MAX_COMPONENT_BYTES))
    }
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
pub fn display_path(p: &Path) -> PathBuf {
    normalize_for_prefix(p)
}

fn normalize_for_prefix(p: &Path) -> PathBuf {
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
        let check_dir = if dir.exists() {
            dir.to_path_buf()
        } else {
            dir.parent().map(Path::to_path_buf)?
        };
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
