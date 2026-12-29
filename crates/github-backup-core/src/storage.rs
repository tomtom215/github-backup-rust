// SPDX-License-Identifier: MIT
// Copyright 2026 Tom F

//! Storage abstraction for writing backup artefacts.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use github_backup_types::atomic_file;
use serde::Serialize;
use tracing::{info, warn};

use crate::error::CoreError;

/// Abstraction over writing backup artefacts to a persistent store.
///
/// The only production implementation is [`FsStorage`], which writes to the
/// real filesystem. Tests can substitute a no-op or in-memory implementation
/// to avoid touching the filesystem.
pub trait Storage: Send + Sync {
    /// Writes a serialisable value as a pretty-printed JSON file at `path`,
    /// creating parent directories as needed.
    ///
    /// # Errors
    ///
    /// Returns [`CoreError`] if directories cannot be created, the value
    /// cannot be serialised, or the file cannot be written.
    fn write_json<T: Serialize>(&self, path: &Path, value: &T) -> Result<(), CoreError>;

    /// Writes raw bytes to `path`, creating parent directories as needed.
    ///
    /// Used for downloading release asset binaries.
    ///
    /// # Errors
    ///
    /// Returns [`CoreError`] if directories cannot be created or the file
    /// cannot be written.
    fn write_bytes(&self, path: &Path, data: &[u8]) -> Result<(), CoreError>;

    /// Reads the file at `path`, returning `None` if it does not exist.
    ///
    /// Used to merge a fresh API listing into what a previous run already
    /// stored, so that items GitHub no longer returns (deleted issues) are
    /// never lost from the backup.
    ///
    /// # Errors
    ///
    /// Returns [`CoreError`] for any I/O failure other than "not found".
    fn read(&self, path: &Path) -> Result<Option<Vec<u8>>, CoreError>;

    /// Returns `true` if the given path already exists.
    fn exists(&self, path: &Path) -> bool;

    /// Returns the size in bytes of the file at `path`, or `None` if it does
    /// not exist (or the store cannot tell).
    fn file_size(&self, _path: &Path) -> Option<u64> {
        None
    }

    /// Opens the file at `path` for reading; `Ok(None)` if it does not exist
    /// (or the store cannot read files back).
    ///
    /// # Errors
    ///
    /// Returns [`CoreError`] if the file exists but cannot be opened.
    fn open_read(&self, _path: &Path) -> Result<Option<Box<dyn Read + Send>>, CoreError> {
        Ok(None)
    }

    /// Removes the file at `path`; a file that does not exist is not an error.
    ///
    /// Used to retire files the backup itself wrote at an old location
    /// (release checksum sidecars).
    ///
    /// # Errors
    ///
    /// Returns [`CoreError`] if the file exists but cannot be removed, or if
    /// the store does not support removal (the default).
    fn remove_file(&self, path: &Path) -> Result<(), CoreError> {
        Err(unsupported(
            path,
            "this storage does not support removing files",
        ))
    }

    /// Moves the file or directory `from` to `to` (which must not exist).
    /// Returns `false`, changing nothing, if `from` does not exist.
    ///
    /// Used to set aside the backup of a repository that was deleted and
    /// recreated under the same name.
    ///
    /// # Errors
    ///
    /// Returns [`CoreError`] if `to` exists or the move fails, or if the store
    /// does not support moving (the default).
    fn rename(&self, from: &Path, to: &Path) -> Result<bool, CoreError> {
        let _ = to;
        Err(unsupported(
            from,
            "this storage does not support moving files",
        ))
    }

    /// Starts writing a file of unknown size at `path` chunk by chunk.
    ///
    /// Nothing appears at `path` until [`PendingFile::finish`] succeeds, and
    /// then it appears atomically: an interrupted or failed download never
    /// leaves a truncated file behind.  Dropping the [`PendingFile`] without
    /// finishing discards what was written.  Used for release assets, which
    /// can be gigabytes and are never held in memory.
    ///
    /// # Errors
    ///
    /// Returns [`CoreError`] if the destination cannot be prepared, or if the
    /// store does not support streamed writes (the default).
    fn begin_write(&self, path: &Path) -> Result<Box<dyn PendingFile>, CoreError> {
        Err(CoreError::io(
            path.display(),
            std::io::Error::new(
                std::io::ErrorKind::Unsupported,
                "this storage does not support streamed writes",
            ),
        ))
    }
}

fn unsupported(path: &Path, what: &str) -> CoreError {
    CoreError::io(
        path.display(),
        std::io::Error::new(std::io::ErrorKind::Unsupported, what.to_string()),
    )
}

/// A file being written incrementally; see [`Storage::begin_write`].
pub trait PendingFile: Send {
    /// Appends `chunk` to the file.
    ///
    /// # Errors
    ///
    /// Returns the I/O error (disk full, ...); the file is then unusable.
    fn write_chunk(&mut self, chunk: &[u8]) -> std::io::Result<()>;

    /// Makes the file visible at its destination, replacing an existing file
    /// atomically.
    ///
    /// # Errors
    ///
    /// Returns [`CoreError`] if the data cannot be flushed or moved into place.
    fn finish(self: Box<Self>) -> Result<(), CoreError>;
}

/// Production [`Storage`] implementation backed by the real filesystem.
#[derive(Debug, Clone)]
pub struct FsStorage;

impl FsStorage {
    /// Creates a new [`FsStorage`].
    #[must_use]
    pub fn new() -> Self {
        Self
    }
}

impl Default for FsStorage {
    fn default() -> Self {
        Self::new()
    }
}

impl Storage for FsStorage {
    fn write_json<T: Serialize>(&self, path: &Path, value: &T) -> Result<(), CoreError> {
        let json = serde_json::to_string_pretty(value)?;
        write_atomic(path, json.as_bytes())
    }

    fn write_bytes(&self, path: &Path, data: &[u8]) -> Result<(), CoreError> {
        write_atomic(path, data)
    }

    fn read(&self, path: &Path) -> Result<Option<Vec<u8>>, CoreError> {
        match std::fs::read(path) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(CoreError::io(path.display(), e)),
        }
    }

    fn exists(&self, path: &Path) -> bool {
        path.exists()
    }

    fn file_size(&self, path: &Path) -> Option<u64> {
        std::fs::metadata(path)
            .ok()
            .filter(|m| m.is_file())
            .map(|m| m.len())
    }

    fn open_read(&self, path: &Path) -> Result<Option<Box<dyn Read + Send>>, CoreError> {
        match std::fs::File::open(path) {
            Ok(file) => Ok(Some(Box::new(file))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(CoreError::io(path.display(), e)),
        }
    }

    fn remove_file(&self, path: &Path) -> Result<(), CoreError> {
        match std::fs::remove_file(path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                Err(CoreError::io(path.display(), e))
            }
            _ => Ok(()),
        }
    }

    fn rename(&self, from: &Path, to: &Path) -> Result<bool, CoreError> {
        if std::fs::symlink_metadata(from).is_err() {
            return Ok(false);
        }
        if std::fs::symlink_metadata(to).is_ok() {
            return Err(CoreError::io(
                to.display(),
                std::io::Error::new(
                    std::io::ErrorKind::AlreadyExists,
                    format!("cannot move {} here: it already exists", from.display()),
                ),
            ));
        }
        ensure_parent(to)?;
        std::fs::rename(from, to).map_err(|e| CoreError::io(from.display(), e))?;
        Ok(true)
    }

    fn begin_write(&self, path: &Path) -> Result<Box<dyn PendingFile>, CoreError> {
        ensure_parent(path)?;
        // Same directory as the destination, so the final rename is atomic.
        let temp = atomic_file::temp_path(path, "part");
        let file = std::fs::File::create(&temp).map_err(|e| CoreError::io(temp.display(), e))?;
        Ok(Box::new(FsPendingFile {
            file: Some(file),
            temp,
            dest: path.to_path_buf(),
        }))
    }
}

/// [`PendingFile`] backed by a temporary `.<name>.part-<pid>-<n>` file next to
/// the destination.
struct FsPendingFile {
    file: Option<std::fs::File>,
    temp: PathBuf,
    dest: PathBuf,
}

impl PendingFile for FsPendingFile {
    fn write_chunk(&mut self, chunk: &[u8]) -> std::io::Result<()> {
        match self.file.as_mut() {
            Some(file) => file.write_all(chunk),
            None => Err(std::io::Error::other("file already finished")),
        }
    }

    fn finish(mut self: Box<Self>) -> Result<(), CoreError> {
        if let Some(file) = self.file.take() {
            file.sync_all()
                .map_err(|e| CoreError::io(self.temp.display(), e))?;
        }
        std::fs::rename(&self.temp, &self.dest).map_err(|e| CoreError::io(self.dest.display(), e))
    }
}

impl Drop for FsPendingFile {
    fn drop(&mut self) {
        // Still present when the download failed or was abandoned; after a
        // successful `finish` the rename has already moved it.
        if self.file.take().is_some() || self.temp.exists() {
            let _ = std::fs::remove_file(&self.temp);
        }
    }
}

/// Writes `data` to `path` so that a reader, a killed process or a power cut
/// never observes a half-written or empty file: the bytes go to a uniquely
/// named sibling temporary file, which is synced to the disk and then renamed
/// over the destination (see [`atomic_file`] for the details and the cost).
///
/// The temporary file is removed again if the write or the rename fails.
pub(crate) fn write_atomic(path: &Path, data: &[u8]) -> Result<(), CoreError> {
    atomic_file::write(path, data).map_err(|e| CoreError::io(path.display(), e))
}

/// Deletes the temporary files ([`atomic_file::is_temp_name`]) that a killed
/// run left anywhere under `root`, and returns how many were removed.
///
/// Call it only while holding the lock for `root`: then no other run can be
/// writing there, and every temporary file is a leftover.  Left in place they
/// would end up in the manifest, the S3 upload and the disk usage.
pub fn sweep_temp_files(root: &Path) -> usize {
    let mut removed = 0;
    let mut dirs = vec![root.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                dirs.push(entry.path());
            } else if kind.is_file()
                && entry
                    .file_name()
                    .to_str()
                    .is_some_and(atomic_file::is_temp_name)
            {
                match std::fs::remove_file(entry.path()) {
                    Ok(()) => removed += 1,
                    Err(e) => {
                        warn!(file = %entry.path().display(), error = %e, "could not remove a leftover temporary file")
                    }
                }
            }
        }
    }
    if removed > 0 {
        info!(root = %root.display(), removed, "removed temporary files left by an interrupted run");
    }
    removed
}

fn ensure_parent(path: &Path) -> Result<(), CoreError> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| CoreError::io(parent.display(), e))?;
    }
    Ok(())
}

/// In-memory [`Storage`] for tests; collects written paths but does not touch
/// the filesystem.
#[cfg(test)]
pub(crate) mod test_support {
    use super::*;
    use std::collections::HashMap;
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};

    /// A [`Storage`] implementation that records writes in memory.
    #[derive(Debug, Clone, Default)]
    pub struct MemStorage {
        inner: Arc<Mutex<HashMap<PathBuf, Vec<u8>>>>,
    }

    impl MemStorage {
        /// Returns the stored bytes at `path`, or `None`.
        pub fn get(&self, path: &Path) -> Option<Vec<u8>> {
            self.inner.lock().unwrap().get(path).cloned()
        }

        /// Returns every path that has been written.
        pub fn written_paths(&self) -> Vec<PathBuf> {
            self.inner.lock().unwrap().keys().cloned().collect()
        }

        /// Returns the number of paths that have been written.
        pub fn len(&self) -> usize {
            self.inner.lock().unwrap().len()
        }
    }

    impl Storage for MemStorage {
        fn write_json<T: Serialize>(&self, path: &Path, value: &T) -> Result<(), CoreError> {
            let json = serde_json::to_vec_pretty(value)?;
            self.inner.lock().unwrap().insert(path.to_path_buf(), json);
            Ok(())
        }

        fn write_bytes(&self, path: &Path, data: &[u8]) -> Result<(), CoreError> {
            self.inner
                .lock()
                .unwrap()
                .insert(path.to_path_buf(), data.to_vec());
            Ok(())
        }

        fn read(&self, path: &Path) -> Result<Option<Vec<u8>>, CoreError> {
            Ok(self.inner.lock().unwrap().get(path).cloned())
        }

        fn exists(&self, path: &Path) -> bool {
            self.inner.lock().unwrap().contains_key(path)
        }

        fn file_size(&self, path: &Path) -> Option<u64> {
            self.inner
                .lock()
                .unwrap()
                .get(path)
                .map(|data| data.len() as u64)
        }

        fn open_read(&self, path: &Path) -> Result<Option<Box<dyn Read + Send>>, CoreError> {
            Ok(self
                .get(path)
                .map(|data| Box::new(std::io::Cursor::new(data)) as Box<dyn Read + Send>))
        }

        fn remove_file(&self, path: &Path) -> Result<(), CoreError> {
            self.inner.lock().unwrap().remove(path);
            Ok(())
        }

        /// Moves `from` and, as a directory would, every path below it.
        fn rename(&self, from: &Path, to: &Path) -> Result<bool, CoreError> {
            let mut files = self.inner.lock().unwrap();
            if files.keys().any(|p| p.starts_with(to)) {
                return Err(CoreError::io(
                    to.display(),
                    std::io::Error::from(std::io::ErrorKind::AlreadyExists),
                ));
            }
            let moved: Vec<PathBuf> = files
                .keys()
                .filter(|p| p.starts_with(from))
                .cloned()
                .collect();
            for path in &moved {
                let data = files.remove(path).expect("listed");
                let rest = path.strip_prefix(from).expect("prefix");
                let target = if rest.as_os_str().is_empty() {
                    to.to_path_buf()
                } else {
                    to.join(rest)
                };
                files.insert(target, data);
            }
            Ok(!moved.is_empty())
        }

        fn begin_write(&self, path: &Path) -> Result<Box<dyn PendingFile>, CoreError> {
            Ok(Box::new(MemPendingFile {
                store: self.clone(),
                path: path.to_path_buf(),
                data: Vec::new(),
            }))
        }
    }

    /// In-memory [`PendingFile`]: the data lands in the store on `finish`.
    struct MemPendingFile {
        store: MemStorage,
        path: PathBuf,
        data: Vec<u8>,
    }

    impl PendingFile for MemPendingFile {
        fn write_chunk(&mut self, chunk: &[u8]) -> std::io::Result<()> {
            self.data.extend_from_slice(chunk);
            Ok(())
        }

        fn finish(self: Box<Self>) -> Result<(), CoreError> {
            self.store.write_bytes(&self.path, &self.data)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn fs_storage_write_json_creates_file_and_parent_dirs() {
        let dir = tempdir().expect("tempdir");
        let path = dir.path().join("sub").join("data.json");
        let storage = FsStorage::new();

        let data = serde_json::json!({"key": "value"});
        storage.write_json(&path, &data).expect("write_json");

        assert!(path.exists());
        let contents = std::fs::read_to_string(&path).expect("read");
        assert!(contents.contains("\"key\""));
    }

    #[test]
    fn fs_storage_write_bytes_creates_file() {
        let dir = tempdir().expect("tempdir");
        let path = dir.path().join("asset.bin");
        let storage = FsStorage::new();

        storage.write_bytes(&path, b"hello").expect("write_bytes");

        assert_eq!(std::fs::read(&path).expect("read"), b"hello");
    }

    #[test]
    fn streamed_write_is_invisible_until_finish_then_atomic() {
        let dir = tempdir().expect("tempdir");
        let path = dir.path().join("assets").join("big.bin");
        let storage = FsStorage::new();

        let mut pending = storage.begin_write(&path).expect("begin");
        pending.write_chunk(b"hello ").expect("chunk 1");
        pending.write_chunk(b"world").expect("chunk 2");
        assert!(!path.exists(), "nothing at the destination before finish");

        pending.finish().expect("finish");

        assert_eq!(std::fs::read(&path).expect("read"), b"hello world");
        assert_eq!(storage.file_size(&path), Some(11));
        let leftovers: Vec<_> = std::fs::read_dir(path.parent().expect("parent"))
            .expect("dir")
            .map(|e| e.expect("entry").file_name())
            .collect();
        assert_eq!(leftovers, ["big.bin"], "no temporary file remains");
    }

    #[test]
    fn abandoned_streamed_write_leaves_neither_file_nor_temp_and_keeps_the_old_file() {
        let dir = tempdir().expect("tempdir");
        let path = dir.path().join("asset.bin");
        std::fs::write(&path, b"previous complete copy").expect("seed");
        let storage = FsStorage::new();

        let mut pending = storage.begin_write(&path).expect("begin");
        pending.write_chunk(b"partial").expect("chunk");
        drop(pending); // the download failed half-way

        assert_eq!(
            std::fs::read(&path).expect("read"),
            b"previous complete copy",
            "a failed download must not clobber an existing file"
        );
        let names: Vec<_> = std::fs::read_dir(dir.path())
            .expect("dir")
            .map(|e| e.expect("entry").file_name())
            .collect();
        assert_eq!(names, ["asset.bin"], "the temporary file is removed");
    }

    #[test]
    fn abandoned_streamed_write_of_a_new_file_leaves_nothing() {
        let dir = tempdir().expect("tempdir");
        let path = dir.path().join("new.bin");
        let storage = FsStorage::new();

        let mut pending = storage.begin_write(&path).expect("begin");
        pending.write_chunk(b"partial").expect("chunk");
        drop(pending);

        assert!(!path.exists());
        assert_eq!(std::fs::read_dir(dir.path()).expect("dir").count(), 0);
    }

    #[test]
    fn remove_and_rename_on_the_filesystem() {
        let dir = tempdir().expect("tempdir");
        let storage = FsStorage::new();
        let file = dir.path().join("a").join("x.json");
        storage.write_bytes(&file, b"1").expect("write");

        let moved = dir.path().join("b@1");
        assert!(storage.rename(&dir.path().join("a"), &moved).expect("move"));
        assert_eq!(std::fs::read(moved.join("x.json")).expect("read"), b"1");
        assert!(
            !storage
                .rename(&dir.path().join("a"), &moved)
                .expect("absent")
        );
        storage.write_bytes(&file, b"2").expect("write");
        assert!(
            storage.rename(&dir.path().join("a"), &moved).is_err(),
            "never onto an existing path"
        );

        storage.remove_file(&file).expect("remove");
        assert!(!file.exists());
        storage.remove_file(&file).expect("absent is fine");
    }

    #[test]
    fn open_read_returns_content_or_none() {
        let dir = tempdir().expect("tempdir");
        let path = dir.path().join("f.txt");
        std::fs::write(&path, b"content").expect("write");
        let storage = FsStorage::new();

        let mut text = String::new();
        storage
            .open_read(&path)
            .expect("open")
            .expect("exists")
            .read_to_string(&mut text)
            .expect("read");

        assert_eq!(text, "content");
        assert!(
            storage
                .open_read(&dir.path().join("missing"))
                .expect("no error")
                .is_none()
        );
        assert_eq!(storage.file_size(&dir.path().join("missing")), None);
    }

    #[test]
    fn fs_storage_read_returns_none_for_a_missing_file_and_bytes_otherwise() {
        let dir = tempdir().expect("tempdir");
        let storage = FsStorage::new();
        let path = dir.path().join("a.json");
        assert_eq!(storage.read(&path).expect("read missing"), None);
        storage.write_bytes(&path, b"hi").expect("write");
        assert_eq!(storage.read(&path).expect("read"), Some(b"hi".to_vec()));
    }

    #[test]
    fn fs_storage_read_reports_errors_other_than_not_found() {
        let dir = tempdir().expect("tempdir");
        // Reading a directory as a file is an error that must not look like "absent".
        let err = FsStorage::new().read(dir.path()).expect_err("must fail");
        assert!(matches!(err, CoreError::Io { .. }), "{err:?}");
    }

    #[test]
    fn fs_storage_write_replaces_content_and_leaves_no_temp_file() {
        let dir = tempdir().expect("tempdir");
        let storage = FsStorage::new();
        let path = dir.path().join("issues.json");
        storage
            .write_json(&path, &serde_json::json!([1, 2, 3]))
            .expect("first write");
        storage
            .write_json(&path, &serde_json::json!(["new"]))
            .expect("second write");
        let text = std::fs::read_to_string(&path).expect("read");
        assert!(text.contains("new") && !text.contains('1'), "{text}");
        let leftovers: Vec<_> = std::fs::read_dir(dir.path())
            .expect("list")
            .filter_map(Result::ok)
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(leftovers, vec!["issues.json".to_string()], "{leftovers:?}");
    }

    /// A failed write must leave the previous complete file untouched (the
    /// old `std::fs::write` truncated it first).
    #[cfg(unix)]
    #[test]
    fn fs_storage_failed_write_keeps_the_previous_file_intact() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempdir().expect("tempdir");
        let storage = FsStorage::new();
        let path = dir.path().join("keep.json");
        storage.write_bytes(&path, b"previous").expect("seed");
        // A read-only directory makes creating the temp file fail.
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o555))
            .expect("chmod");
        let result = storage.write_bytes(&path, b"replacement");
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o755))
            .expect("restore chmod");
        if result.is_ok() {
            // Running as root ignores directory permissions; nothing to prove then.
            return;
        }
        assert_eq!(std::fs::read(&path).expect("read"), b"previous");
    }

    /// Regression: temporary files of a killed run were never removed and
    /// ended up in the manifest and the S3 upload.
    #[test]
    fn leftover_temporary_files_are_swept_and_data_is_kept() {
        let dir = tempdir().expect("tempdir");
        let root = dir.path();
        let nested = root.join("repos").join("r");
        std::fs::create_dir_all(&nested).expect("mkdir");
        let leftovers = [
            root.join(".repos.json.tmp-4242"),
            nested.join(".issues.json.tmp-4242-7"),
            nested.join(".asset.bin.part-4242-8"),
            root.join("backup_checkpoint.tmp"),
        ];
        let data = [
            root.join("repos.json"),
            nested.join("issues.json"),
            nested.join(".hidden"),
        ];
        for path in leftovers.iter().chain(&data) {
            std::fs::write(path, b"x").expect("write");
        }
        assert_eq!(sweep_temp_files(root), leftovers.len());
        for path in &leftovers {
            assert!(!path.exists(), "{}", path.display());
        }
        for path in &data {
            assert!(path.exists(), "{}", path.display());
        }
        assert_eq!(sweep_temp_files(&root.join("missing")), 0);
    }

    #[test]
    fn fs_storage_exists_returns_false_for_missing_path() {
        let storage = FsStorage::new();
        assert!(!storage.exists(Path::new("/nonexistent/path/file.json")));
    }

    #[test]
    fn fs_storage_exists_returns_true_for_existing_file() {
        let dir = tempdir().expect("tempdir");
        let path = dir.path().join("exists.txt");
        std::fs::write(&path, b"").expect("create file");
        let storage = FsStorage::new();
        assert!(storage.exists(&path));
    }
}
