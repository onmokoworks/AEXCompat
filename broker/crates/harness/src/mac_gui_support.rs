//! Cross-platform pure-Rust helpers for macOS GUI follow-up features (#1850).
//!
//! Kept outside `#[cfg(target_os = "macos")]` so every rule—dependency notices,
//! file hash caching, live-render `.artifact` cleanup, and 16/32 bpc chain pixel
//! transport conversion—is compiled and unit-tested on both Windows and macOS.

#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

use aexcompat_broker::image_render::RenderPixelFormat;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, VecDeque};
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Maximum dimensions accepted by the macOS x64 resident guest.
pub(crate) const MAC_GUEST_MAX_WIDTH: u32 = 3840;
pub(crate) const MAC_GUEST_MAX_HEIGHT: u32 = 2160;

/// How a session dependency DLL entered the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DependencyOrigin {
    /// Eagerly imported via the PE import directory (directly or transitively).
    NormalImport,
    /// Imported only via the PE delay-import directory.
    DelayImport,
    /// Manually added by the user.
    Manual,
}

/// Early notice shown on macOS as soon as an AEX with dependency DLLs is loaded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MacDependencyNotice {
    pub(crate) normal_count: usize,
    pub(crate) delay_count: usize,
    pub(crate) manual_count: usize,
    pub(crate) names: Vec<String>,
    pub(crate) english: String,
    pub(crate) japanese: String,
}

/// Summarizes why an AEX with adjacent or manually added dependency DLLs cannot
/// render in the macOS x64 guest.
///
/// Delay-load DLLs are counted explicitly because the GUI stages them into
/// `approved_dependencies` and the macOS guest backend rejects any non-empty
/// dependency list fail-closed at render time.
pub(crate) fn mac_dependency_notice<'a>(
    dependencies: impl IntoIterator<Item = (&'a Path, DependencyOrigin)>,
) -> Option<MacDependencyNotice> {
    let mut normal_count = 0usize;
    let mut delay_count = 0usize;
    let mut manual_count = 0usize;
    let mut names = Vec::new();
    for (path, origin) in dependencies {
        match origin {
            DependencyOrigin::NormalImport => normal_count += 1,
            DependencyOrigin::DelayImport => delay_count += 1,
            DependencyOrigin::Manual => manual_count += 1,
        }
        let name = path
            .file_name()
            .and_then(|value| value.to_str())
            .unwrap_or("<invalid>")
            .to_owned();
        names.push(name);
    }
    let total = names.len();
    if total == 0 {
        return None;
    }

    const MAX_SHOWN_NAMES: usize = 4;
    let shown = if names.len() > MAX_SHOWN_NAMES {
        format!(
            "{}, +{} more",
            names[..MAX_SHOWN_NAMES].join(", "),
            names.len() - MAX_SHOWN_NAMES
        )
    } else {
        names.join(", ")
    };

    let mut english_parts = Vec::new();
    let mut japanese_parts = Vec::new();
    if normal_count > 0 {
        english_parts.push(format!("{normal_count} normal"));
        japanese_parts.push(format!("通常 {normal_count}"));
    }
    if delay_count > 0 {
        english_parts.push(format!("{delay_count} delay-load"));
        japanese_parts.push(format!("遅延読み込み {delay_count}"));
    }
    if manual_count > 0 {
        english_parts.push(format!("{manual_count} manual"));
        japanese_parts.push(format!("手動追加 {manual_count}"));
    }
    let breakdown_en = english_parts.join(", ");
    let breakdown_ja = japanese_parts.join("・");

    let delay_note_en = if delay_count > 0 {
        " Delay-load DLLs are counted because they are staged as session dependencies."
    } else {
        ""
    };
    let delay_note_ja = if delay_count > 0 {
        "遅延読み込み DLL もセッション依存として扱われるため対象に含めています。"
    } else {
        ""
    };

    let english = format!(
        "Cannot render on macOS: this AEX has {total} dependency DLL(s) ({breakdown_en}: {shown}). The macOS x64 guest does not load dependency DLLs.{delay_note_en}"
    );
    let japanese = format!(
        "macOS では描画できません: この AEX には {total} 個の依存 DLL があります（{breakdown_ja}: {shown}）。macOS の x64 guest は依存 DLL を読み込めません。{delay_note_ja}"
    );

    Some(MacDependencyNotice {
        normal_count,
        delay_count,
        manual_count,
        names,
        english,
        japanese,
    })
}

/// Metadata key for cached SHA-256 digests.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct FileHashKey {
    path: PathBuf,
    len: u64,
    modified: SystemTime,
}

/// Bounded SHA-256 cache keyed by `(canonical_path, file_len, modified_time)`.
///
/// Always queries live filesystem metadata first and fails closed on any
/// canonicalize, metadata, or read error—never returning a stale hash for a
/// missing, replaced, or modified file.
pub(crate) struct FileHashCache {
    max_entries: usize,
    entries: HashMap<FileHashKey, String>,
    order: VecDeque<FileHashKey>,
}

impl FileHashCache {
    pub(crate) fn new(max_entries: usize) -> Self {
        Self {
            max_entries: max_entries.max(1),
            entries: HashMap::new(),
            order: VecDeque::new(),
        }
    }

    pub(crate) fn sha256(&mut self, path: &Path) -> io::Result<String> {
        self.sha256_with_reader(path, |canonical| std::fs::read(canonical))
    }

    fn sha256_with_reader<F>(&mut self, path: &Path, read_file: F) -> io::Result<String>
    where
        F: FnOnce(&Path) -> io::Result<Vec<u8>>,
    {
        let canonical = std::fs::canonicalize(path)?;
        let before = std::fs::metadata(&canonical)?;
        if !before.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("hash target is not a regular file: {}", canonical.display()),
            ));
        }
        let len = before.len();
        let modified = before.modified()?;
        let key = FileHashKey {
            path: canonical.clone(),
            len,
            modified,
        };
        if let Some(cached) = self.entries.get(&key) {
            return Ok(cached.clone());
        }

        let bytes = read_file(&canonical)?;
        let digest = format!("{:x}", Sha256::digest(&bytes));

        // Only cache if the file did not change while we were reading it.
        if bytes.len() as u64 == len
            && let Ok(after) = std::fs::metadata(&canonical)
            && after.is_file()
            && after.len() == len
            && after.modified().ok() == Some(modified)
        {
            self.remove_stale_for_path(&canonical);
            self.insert(key, digest.clone());
        }
        Ok(digest)
    }

    fn remove_stale_for_path(&mut self, path: &Path) {
        self.entries.retain(|existing, _| existing.path != path);
        self.order.retain(|existing| existing.path != path);
    }

    fn insert(&mut self, key: FileHashKey, digest: String) {
        while self.entries.len() >= self.max_entries {
            let Some(oldest) = self.order.pop_front() else {
                self.entries.clear();
                break;
            };
            self.entries.remove(&oldest);
        }
        self.order.push_back(key.clone());
        self.entries.insert(key, digest);
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.entries.len()
    }
}

/// Returns true if `name` matches the exact live-render PNG pattern
/// `render-<digits>.png` produced by `HarnessApp::quick_render`.
pub(crate) fn is_live_render_output_name(name: &str) -> bool {
    let Some(rest) = name.strip_prefix("render-") else {
        return false;
    };
    let Some(nonce) = rest.strip_suffix(".png") else {
        return false;
    };
    !nonce.is_empty() && nonce.bytes().all(|byte| byte.is_ascii_digit())
}

/// Returns true if `output_path` is a live-render output inside
/// `<repository>/target/harness-output/render-<digits>.png`.
pub(crate) fn is_live_render_output_path(repository: &Path, output_path: &Path) -> bool {
    let expected_parent = repository.join("target/harness-output");
    let Some(parent) = output_path.parent() else {
        return false;
    };
    let same_parent = parent == expected_parent
        || match (
            std::fs::canonicalize(parent),
            std::fs::canonicalize(&expected_parent),
        ) {
            (Ok(left), Ok(right)) => left == right,
            _ => false,
        };
    if !same_parent {
        return false;
    }
    output_path
        .file_name()
        .and_then(|value| value.to_str())
        .is_some_and(is_live_render_output_name)
}

/// Returns true if `name` matches the exact deep live-render artifact folder
/// pattern `render-<digits>.<digits>.artifact`.
pub(crate) fn is_owned_live_artifact_dir_name(name: &str) -> bool {
    let Some(rest) = name.strip_prefix("render-") else {
        return false;
    };
    let Some(stem) = rest.strip_suffix(".artifact") else {
        return false;
    };
    let Some((nonce, suffix)) = stem.split_once('.') else {
        return false;
    };
    !nonce.is_empty()
        && !suffix.is_empty()
        && nonce.bytes().all(|byte| byte.is_ascii_digit())
        && suffix.bytes().all(|byte| byte.is_ascii_digit())
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ArtifactCleanupReport {
    pub(crate) removed: usize,
    pub(crate) failed: usize,
}

/// Removes stale `render-<nonce>.<suffix>.artifact` directories in
/// `<repository>/target/harness-output`, keeping `keep_dir` (if any) intact.
///
/// Never follows symlinks and never touches files or directories that do not
/// match `is_owned_live_artifact_dir_name`.
pub(crate) fn cleanup_stale_live_render_artifacts(
    repository: &Path,
    keep_dir: Option<&Path>,
) -> io::Result<ArtifactCleanupReport> {
    let root = repository.join("target/harness-output");
    let entries = match std::fs::read_dir(&root) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(ArtifactCleanupReport::default());
        }
        Err(error) => return Err(error),
    };
    let keep_name = keep_dir
        .and_then(|dir| dir.file_name())
        .and_then(|value| value.to_str())
        .filter(|name| is_owned_live_artifact_dir_name(name));
    let mut report = ArtifactCleanupReport::default();
    for entry in entries {
        let Ok(entry) = entry else {
            report.failed += 1;
            continue;
        };
        let Ok(file_type) = entry.file_type() else {
            report.failed += 1;
            continue;
        };
        // Never follow symlinks or directory junctions; only remove real owned directories.
        if file_type.is_symlink() || !file_type.is_dir() {
            continue;
        }
        let file_name = entry.file_name();
        let Some(name) = file_name.to_str() else {
            continue;
        };
        if !is_owned_live_artifact_dir_name(name) {
            continue;
        }
        if keep_name == Some(name) {
            continue;
        }
        match std::fs::remove_dir_all(entry.path()) {
            Ok(()) => report.removed += 1,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(_) => report.failed += 1,
        }
    }
    Ok(report)
}

fn pixel_format_bytes_per_pixel(format: RenderPixelFormat) -> usize {
    match format {
        RenderPixelFormat::Argb8 => 4,
        RenderPixelFormat::Argb16 => 8,
        RenderPixelFormat::Argb32f => 16,
    }
}

/// Converts packed RGBA native chain input into packed ARGB bytes for the macOS
/// x64 guest input slot, validating dimensions, byte length, and finite float
/// samples.
pub(crate) fn rgba_to_argb_for_guest(
    width: u32,
    height: u32,
    format: RenderPixelFormat,
    rgba: &[u8],
) -> io::Result<Vec<u8>> {
    if width == 0 || height == 0 || width > MAC_GUEST_MAX_WIDTH || height > MAC_GUEST_MAX_HEIGHT {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "macOS guest input dimensions must be 1x1..={MAC_GUEST_MAX_WIDTH}x{MAC_GUEST_MAX_HEIGHT}; got {width}x{height}"
            ),
        ));
    }
    let bpp = pixel_format_bytes_per_pixel(format);
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|pixels| pixels.checked_mul(bpp))
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "input size overflow"))?;
    if rgba.len() != expected {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "native input has {} bytes, expected {expected} for {width}x{height} {}",
                rgba.len(),
                format.report_name()
            ),
        ));
    }
    if format == RenderPixelFormat::Argb32f
        && rgba
            .chunks_exact(4)
            .any(|word| !f32::from_le_bytes(word.try_into().unwrap()).is_finite())
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "native float input contains a non-finite sample",
        ));
    }
    let component_bytes = bpp / 4;
    let mut argb = Vec::with_capacity(rgba.len());
    for pixel in rgba.chunks_exact(bpp) {
        argb.extend_from_slice(&pixel[3 * component_bytes..]);
        argb.extend_from_slice(&pixel[..3 * component_bytes]);
    }
    Ok(argb)
}

/// Converts packed ARGB guest output bytes into packed RGBA bytes for the
/// effect-chain raw transport file (`rgba16le` / `rgba32f-le`).
pub(crate) fn argb_to_rgba_for_chain(
    format: RenderPixelFormat,
    argb: &[u8],
) -> io::Result<Vec<u8>> {
    let bpp = pixel_format_bytes_per_pixel(format);
    if argb.is_empty() || argb.len() % bpp != 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "guest ARGB output length {} is not a non-empty multiple of {bpp}",
                argb.len()
            ),
        ));
    }
    let component_bytes = bpp / 4;
    let mut rgba = Vec::with_capacity(argb.len());
    for pixel in argb.chunks_exact(bpp) {
        rgba.extend_from_slice(&pixel[component_bytes..]);
        rgba.extend_from_slice(&pixel[..component_bytes]);
    }
    Ok(rgba)
}

/// Computes a domain-separated SHA-256 identity for raw native chain inputs,
/// including width, height, and pixel format so buffers with identical pixel
/// bytes but different geometry (e.g. `2x4` vs `4x2`) never share a resident
/// guest session.
pub(crate) fn raw_argb_session_input_sha256(
    width: u32,
    height: u32,
    format: RenderPixelFormat,
    argb: &[u8],
) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"aexcompat.raw-argb-v1:");
    hasher.update(width.to_le_bytes());
    hasher.update(height.to_le_bytes());
    hasher.update(format.report_name().as_bytes());
    hasher.update(b":");
    hasher.update(argb);
    format!("{:x}", hasher.finalize())
}

/// Returns the raw sidecar extension expected by `effect_chain::run_effect_chain`
/// for deep formats.
pub(crate) fn chain_raw_extension_for_format(format: RenderPixelFormat) -> Option<&'static str> {
    match format {
        RenderPixelFormat::Argb8 => None,
        RenderPixelFormat::Argb16 => Some("rgba16le"),
        RenderPixelFormat::Argb32f => Some("rgba32f-le"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::time::Duration;

    fn temp_dir(name: &str) -> PathBuf {
        let nonce = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "aexcompat-mac-gui-support-{name}-{}-{nonce}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn mac_dependency_notice_returns_none_when_empty() {
        let notice = mac_dependency_notice(std::iter::empty());
        assert!(notice.is_none());
    }

    #[test]
    fn mac_dependency_notice_counts_normal_delay_and_manual_dlls() {
        let p1 = PathBuf::from("C:/plugins/helper.dll");
        let p2 = PathBuf::from("C:/plugins/optional_delay.dll");
        let p3 = PathBuf::from("C:/plugins/extra.dll");
        let notice = mac_dependency_notice([
            (p1.as_path(), DependencyOrigin::NormalImport),
            (p2.as_path(), DependencyOrigin::DelayImport),
            (p3.as_path(), DependencyOrigin::Manual),
        ])
        .expect("non-empty dependencies must produce a notice");

        assert_eq!(notice.normal_count, 1);
        assert_eq!(notice.delay_count, 1);
        assert_eq!(notice.manual_count, 1);
        assert_eq!(
            notice.names,
            vec!["helper.dll", "optional_delay.dll", "extra.dll"]
        );
        assert!(notice.english.contains("Cannot render on macOS"));
        assert!(notice.english.contains("1 normal"));
        assert!(notice.english.contains("1 delay-load"));
        assert!(notice.english.contains("1 manual"));
        assert!(notice.english.contains("Delay-load DLLs are counted"));
        assert!(notice.japanese.contains("macOS では描画できません"));
        assert!(notice.japanese.contains("遅延読み込み 1"));
    }

    #[test]
    fn mac_dependency_notice_truncates_long_name_list() {
        let paths: Vec<PathBuf> = (0..6)
            .map(|i| PathBuf::from(format!("C:/plugins/dep{i}.dll")))
            .collect();
        let notice = mac_dependency_notice(
            paths
                .iter()
                .map(|path| (path.as_path(), DependencyOrigin::NormalImport)),
        )
        .unwrap();
        assert_eq!(notice.normal_count, 6);
        assert!(
            notice
                .english
                .contains("dep0.dll, dep1.dll, dep2.dll, dep3.dll, +2 more")
        );
        assert!(!notice.english.contains("Delay-load DLLs are counted"));
    }

    #[test]
    fn file_hash_cache_hits_on_unchanged_file_and_invalidates_on_change_or_delete() {
        let dir = temp_dir("hash-cache");
        let file = dir.join("sample.bin");
        std::fs::write(&file, b"hello world").unwrap();

        let mut cache = FileHashCache::new(4);
        let reads = Cell::new(0usize);

        let first = cache
            .sha256_with_reader(&file, |path| {
                reads.set(reads.get() + 1);
                std::fs::read(path)
            })
            .unwrap();
        assert_eq!(reads.get(), 1);
        assert_eq!(cache.len(), 1);

        // Second call with identical size + mtime must hit the cache without reading.
        let second = cache
            .sha256_with_reader(&file, |path| {
                reads.set(reads.get() + 1);
                std::fs::read(path)
            })
            .unwrap();
        assert_eq!(first, second);
        assert_eq!(reads.get(), 1);

        // Size change must invalidate and re-read.
        std::fs::write(&file, b"hello world!").unwrap();
        let third = cache
            .sha256_with_reader(&file, |path| {
                reads.set(reads.get() + 1);
                std::fs::read(path)
            })
            .unwrap();
        assert_ne!(third, first);
        assert_eq!(reads.get(), 2);
        // Stale entry for the same path should have been evicted.
        assert_eq!(cache.len(), 1);

        // Same-size edit with explicit mtime bump must invalidate and re-read.
        std::fs::write(&file, b"HELLO WORLD!").unwrap();
        let future = SystemTime::now() + Duration::from_secs(5);
        std::fs::File::options()
            .write(true)
            .open(&file)
            .unwrap()
            .set_modified(future)
            .unwrap();
        let fourth = cache
            .sha256_with_reader(&file, |path| {
                reads.set(reads.get() + 1);
                std::fs::read(path)
            })
            .unwrap();
        assert_ne!(fourth, third);
        assert_eq!(reads.get(), 3);
        assert_eq!(cache.len(), 1);

        // Deleted file must fail closed, never return a cached hash.
        std::fs::remove_file(&file).unwrap();
        assert!(cache.sha256(&file).is_err());

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn file_hash_cache_enforces_capacity_bound() {
        let dir = temp_dir("hash-capacity");
        let mut cache = FileHashCache::new(2);
        for index in 0..4 {
            let file = dir.join(format!("f{index}.bin"));
            std::fs::write(&file, format!("payload-{index}")).unwrap();
            cache.sha256(&file).unwrap();
            assert!(cache.len() <= 2);
        }
        assert_eq!(cache.len(), 2);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn cleanup_stale_live_render_artifacts_only_removes_owned_stale_dirs() {
        let repo = temp_dir("artifact-cleanup");
        let output_dir = repo.join("target/harness-output");
        std::fs::create_dir_all(&output_dir).unwrap();

        let stale_1 = output_dir.join("render-100.200.artifact");
        let stale_2 = output_dir.join("render-101.201.artifact");
        let keep = output_dir.join("render-102.202.artifact");
        let user_dir = output_dir.join("my-export.123.artifact");
        let unrelated_dir = output_dir.join("render-notes.artifact");
        let owned_name_file = output_dir.join("render-999.888.artifact");

        for dir in [&stale_1, &stale_2, &keep, &user_dir, &unrelated_dir] {
            std::fs::create_dir_all(dir).unwrap();
            std::fs::write(dir.join("output.png"), b"png").unwrap();
        }
        std::fs::write(&owned_name_file, b"not a directory").unwrap();

        let report = cleanup_stale_live_render_artifacts(&repo, Some(&keep)).unwrap();
        assert_eq!(report.removed, 2);
        assert_eq!(report.failed, 0);

        assert!(!stale_1.exists());
        assert!(!stale_2.exists());
        assert!(keep.is_dir());
        assert!(user_dir.is_dir());
        assert!(unrelated_dir.is_dir());
        assert!(owned_name_file.is_file());

        // Passing None removes the last remaining owned artifact directory too.
        let report_all = cleanup_stale_live_render_artifacts(&repo, None).unwrap();
        assert_eq!(report_all.removed, 1);
        assert!(!keep.exists());
        assert!(user_dir.is_dir());

        std::fs::remove_dir_all(&repo).unwrap();
    }

    #[test]
    fn live_render_output_path_predicate_is_strict() {
        let repo = temp_dir("live-path");
        let output_dir = repo.join("target/harness-output");
        std::fs::create_dir_all(&output_dir).unwrap();

        assert!(is_live_render_output_path(
            &repo,
            &output_dir.join("render-123456789.png")
        ));
        assert!(!is_live_render_output_path(
            &repo,
            &output_dir.join("aex-output.png")
        ));
        assert!(!is_live_render_output_path(
            &repo,
            &output_dir.join("render-abc.png")
        ));
        assert!(!is_live_render_output_path(
            &repo,
            &repo.join("render-123456789.png")
        ));

        std::fs::remove_dir_all(&repo).unwrap();
    }

    #[test]
    fn rgba_argb_chain_roundtrip_preserves_16bit_and_32f_values() {
        // 16-bit AE internal samples (0..=32768), including fine values that would be
        // destroyed by 8-bit quantization.
        let rgba16: Vec<u8> = [10001u16, 20002, 30003, 32768]
            .into_iter()
            .flat_map(u16::to_le_bytes)
            .collect();
        let argb16 = rgba_to_argb_for_guest(1, 1, RenderPixelFormat::Argb16, &rgba16).unwrap();
        let expected_argb16: Vec<u8> = [32768u16, 10001, 20002, 30003]
            .into_iter()
            .flat_map(u16::to_le_bytes)
            .collect();
        assert_eq!(argb16, expected_argb16);
        let back16 = argb_to_rgba_for_chain(RenderPixelFormat::Argb16, &argb16).unwrap();
        assert_eq!(back16, rgba16);

        // 32-bit float samples including HDR (> 1.0) and negative values.
        let rgba32f: Vec<u8> = [1.75f32, -0.25, 0.123456, 1.0]
            .into_iter()
            .flat_map(f32::to_le_bytes)
            .collect();
        let argb32f = rgba_to_argb_for_guest(1, 1, RenderPixelFormat::Argb32f, &rgba32f).unwrap();
        let expected_argb32f: Vec<u8> = [1.0f32, 1.75, -0.25, 0.123456]
            .into_iter()
            .flat_map(f32::to_le_bytes)
            .collect();
        assert_eq!(argb32f, expected_argb32f);
        let back32f = argb_to_rgba_for_chain(RenderPixelFormat::Argb32f, &argb32f).unwrap();
        assert_eq!(back32f, rgba32f);
    }

    #[test]
    fn rgba_to_argb_for_guest_rejects_invalid_dimensions_length_and_non_finite_float() {
        assert!(rgba_to_argb_for_guest(0, 1, RenderPixelFormat::Argb16, &[]).is_err());
        assert!(
            rgba_to_argb_for_guest(MAC_GUEST_MAX_WIDTH + 1, 1, RenderPixelFormat::Argb8, &[])
                .is_err()
        );
        assert!(rgba_to_argb_for_guest(1, 1, RenderPixelFormat::Argb16, &[0u8; 4]).is_err());

        let nan_pixel: Vec<u8> = [f32::NAN, 0.0, 0.0, 1.0]
            .into_iter()
            .flat_map(f32::to_le_bytes)
            .collect();
        assert!(rgba_to_argb_for_guest(1, 1, RenderPixelFormat::Argb32f, &nan_pixel).is_err());
        assert!(argb_to_rgba_for_chain(RenderPixelFormat::Argb16, &[0u8; 6]).is_err());
    }

    #[test]
    fn raw_argb_session_input_hash_distinguishes_geometry_and_format() {
        let bytes = vec![0u8; 2 * 4 * 8];
        let hash_2x4 = raw_argb_session_input_sha256(2, 4, RenderPixelFormat::Argb16, &bytes);
        let hash_4x2 = raw_argb_session_input_sha256(4, 2, RenderPixelFormat::Argb16, &bytes);
        let hash_same = raw_argb_session_input_sha256(2, 4, RenderPixelFormat::Argb16, &bytes);
        assert_eq!(hash_2x4, hash_same);
        assert_ne!(hash_2x4, hash_4x2);
    }
}
