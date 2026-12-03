// SPDX-License-Identifier: AGPL-3.0-or-later
//! Archives seen as folders.
//!
//! A file inside an archive has a path through the archive: the archive's
//! path, then the entry's (`C:\src\app.zip\docs\readme.md`). [`read_file`]
//! and [`write_file`] take such paths as well as ordinary ones, and
//! [`children`] lists a folder inside an archive.
//!
//! ZIP and tar (also gzipped) are built in. Other kinds come from
//! [`Provider`]s an edition registers (7z and RAR through installed
//! archivers in fast Pro).
//!
//! Speed: an archive's index is read once and kept until the archive
//! changes on disk (size and time); a gzipped tar is unpacked once into a
//! temporary file and read from there by offset; entries read lately stay
//! in memory.

use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use fast_core::path::verbatim;

/// One entry of an archive's index. Folders are implied by the paths.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    /// `/`-separated, no leading or trailing `/`.
    pub path: String,
    pub size: u64,
    pub dir: bool,
    pub modified: Option<SystemTime>,
}

/// An archive kind a provider can make (File > Save As > Archive).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Kind {
    /// The file extension, `zip`, `tar.gz`, `7z`.
    pub ext: &'static str,
    pub label: &'static str,
}

/// Archives of some kinds: how to list, read and write them.
pub trait Provider: Sync {
    /// Opens this file (by its name and its first bytes).
    fn handles(&self, path: &Path, head: &[u8]) -> bool;
    fn list(&self, archive: &Path) -> Result<Vec<Item>, String>;
    fn read(&self, archive: &Path, entry: &str) -> Result<Vec<u8>, String>;
    /// Add or replace one entry.
    fn write(&self, archive: &Path, entry: &str, data: &[u8]) -> Result<(), String>;
    /// The kinds it can create, for Save As.
    fn kinds(&self) -> Vec<Kind>;
    /// A new archive of `kind` holding one entry.
    fn create(&self, archive: &Path, kind: &str, entry: &str, data: &[u8]) -> Result<(), String>;
}

static PROVIDERS: Mutex<Vec<&'static dyn Provider>> = Mutex::new(Vec::new());

/// Add an edition's provider; it comes after the built-in one.
pub fn register(p: &'static dyn Provider) {
    PROVIDERS.lock().unwrap().push(p);
}

fn providers() -> Vec<&'static dyn Provider> {
    let mut v: Vec<&'static dyn Provider> = vec![&BUILTIN];
    v.extend(PROVIDERS.lock().unwrap().iter().copied());
    v
}

fn io_err(e: impl std::fmt::Display) -> std::io::Error {
    std::io::Error::other(e.to_string())
}

// ---------- which files are archives ----------

fn head(path: &Path) -> Option<Vec<u8>> {
    let mut f = std::fs::File::open(verbatim(path)).ok()?;
    let mut b = vec![0u8; 512];
    let n = f.read(&mut b).ok()?;
    b.truncate(n);
    Some(b)
}

/// The provider for an archive file, if it is one.
fn provider_of(path: &Path) -> Option<&'static dyn Provider> {
    // Most files are no archives: decide by name before reading.
    let name = path.file_name()?.to_string_lossy().to_ascii_lowercase();
    if !name.contains('.') {
        return None;
    }
    let ps = providers();
    let by_name: Vec<_> = ps
        .iter()
        .filter(|p| {
            p.kinds()
                .iter()
                .any(|k| name.ends_with(&format!(".{}", k.ext)))
                || p.handles(path, &[])
        })
        .collect();
    if by_name.is_empty() {
        return None;
    }
    // Only now the disk: a folder named x.zip is no archive.
    if !std::fs::metadata(verbatim(path)).ok()?.is_file() {
        return None;
    }
    let h = head(path)?;
    by_name.into_iter().find(|p| p.handles(path, &h)).copied()
}

/// Is this file an archive fast can open as a folder?
pub fn is_archive(path: &Path) -> bool {
    provider_of(path).is_some()
}

/// A path inside an archive: (the archive, the entry). `None` for an
/// ordinary path and for the archive itself.
pub fn split(path: &Path) -> Option<(PathBuf, String)> {
    if std::fs::symlink_metadata(verbatim(path)).is_ok() {
        return None;
    }
    let mut prefix = PathBuf::new();
    let comps: Vec<_> = path.components().collect();
    for (i, c) in comps.iter().enumerate() {
        prefix.push(c);
        if i + 1 < comps.len() && is_archive(&prefix) {
            let rest: Vec<String> = comps[i + 1..]
                .iter()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect();
            return Some((prefix, rest.join("/")));
        }
        if !std::fs::metadata(verbatim(&prefix)).is_ok_and(|m| m.is_dir())
            && i + 1 < comps.len()
            && i > 0
        {
            // A missing folder: nothing further can exist.
            return None;
        }
    }
    None
}

// ---------- caches ----------

/// Size and time of a file: an archive changed when these do.
fn stamp(path: &Path) -> Option<(u64, SystemTime)> {
    let m = std::fs::metadata(verbatim(path)).ok()?;
    Some((m.len(), m.modified().ok()?))
}

type Stamp = (u64, SystemTime);
/// (archive, entry) → when the archive was read, the bytes.
type EntryCache = HashMap<(PathBuf, String), (Stamp, Arc<Vec<u8>>)>;

struct Caches {
    index: HashMap<PathBuf, (Stamp, Arc<Vec<Item>>)>,
    /// Entries read lately: (archive, entry) → bytes; about 64 MB at most.
    data: EntryCache,
    data_bytes: usize,
}

fn caches() -> &'static Mutex<Caches> {
    static C: OnceLock<Mutex<Caches>> = OnceLock::new();
    C.get_or_init(|| {
        Mutex::new(Caches {
            index: HashMap::new(),
            data: HashMap::new(),
            data_bytes: 0,
        })
    })
}

const DATA_LIMIT: usize = 64 << 20;

fn forget(archive: &Path) {
    let mut c = caches().lock().unwrap();
    c.index.remove(archive);
    c.data.retain(|(a, _), _| a != archive);
    c.data_bytes = c.data.values().map(|(_, d)| d.len()).sum();
}

/// The archive's index, read once per version of the file.
pub fn index(archive: &Path) -> std::io::Result<Arc<Vec<Item>>> {
    let st = stamp(archive).ok_or_else(|| io_err("the archive cannot be read"))?;
    if let Some((s, i)) = caches().lock().unwrap().index.get(archive) {
        if *s == st {
            return Ok(i.clone());
        }
    }
    let p = provider_of(archive).ok_or_else(|| io_err("not an archive fast can open"))?;
    let items = Arc::new(p.list(archive).map_err(io_err)?);
    caches()
        .lock()
        .unwrap()
        .index
        .insert(archive.to_path_buf(), (st, items.clone()));
    Ok(items)
}

// ---------- the folder view ----------

/// One child of a folder inside an archive.
#[derive(Clone, Debug, PartialEq)]
pub struct Child {
    pub name: String,
    /// The path through the archive.
    pub path: PathBuf,
    pub is_dir: bool,
    pub modified: Option<SystemTime>,
}

/// The children of `dir` when it is an archive or a folder inside one:
/// folders first, names without case. `None`: an ordinary folder.
pub fn children(dir: &Path) -> Option<std::io::Result<Vec<Child>>> {
    let (archive, inner) = if is_archive(dir) {
        (dir.to_path_buf(), String::new())
    } else {
        split(dir)?
    };
    Some(index(&archive).map(|items| {
        let prefix = if inner.is_empty() {
            String::new()
        } else {
            format!("{inner}/")
        };
        let mut seen: HashMap<String, Child> = HashMap::new();
        for it in items.iter() {
            let Some(rest) = it.path.strip_prefix(&prefix) else {
                continue;
            };
            if rest.is_empty() {
                continue;
            }
            let (name, deeper) = match rest.split_once('/') {
                Some((n, _)) => (n, true),
                None => (rest, it.dir),
            };
            let e = seen.entry(name.to_lowercase()).or_insert_with(|| Child {
                name: name.to_string(),
                path: dir.join(name),
                is_dir: deeper,
                modified: None,
            });
            e.is_dir |= deeper;
            if !deeper {
                e.modified = it.modified.or(e.modified);
            }
        }
        let mut out: Vec<Child> = seen.into_values().collect();
        out.sort_by(|a, b| {
            b.is_dir
                .cmp(&a.is_dir)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
        out
    }))
}

// ---------- reading and writing through paths ----------

/// An ordinary file or folder, or an entry (or folder) inside an archive.
pub fn exists(path: &Path) -> bool {
    if verbatim(path).exists() {
        return true;
    }
    let Some((archive, entry)) = split(path) else {
        return false;
    };
    let dir = format!("{entry}/");
    index(&archive).is_ok_and(|items| {
        items
            .iter()
            .any(|i| i.path == entry || i.path.starts_with(&dir))
    })
}

/// The bytes of a file: an ordinary one, or one inside an archive.
pub fn read_file(path: &Path) -> std::io::Result<Vec<u8>> {
    match std::fs::read(verbatim(path)) {
        Ok(b) => Ok(b),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => match split(path) {
            Some((archive, entry)) => read_entry(&archive, &entry).map(|d| d.to_vec()),
            None => Err(e),
        },
        Err(e) => Err(e),
    }
}

pub fn read_entry(archive: &Path, entry: &str) -> std::io::Result<Arc<Vec<u8>>> {
    let st = stamp(archive).ok_or_else(|| io_err("the archive cannot be read"))?;
    let key = (archive.to_path_buf(), entry.to_string());
    if let Some((s, d)) = caches().lock().unwrap().data.get(&key) {
        if *s == st {
            return Ok(d.clone());
        }
    }
    let p = provider_of(archive).ok_or_else(|| io_err("not an archive fast can open"))?;
    let d = Arc::new(p.read(archive, entry).map_err(io_err)?);
    let mut c = caches().lock().unwrap();
    if d.len() <= DATA_LIMIT / 4 {
        while c.data_bytes + d.len() > DATA_LIMIT {
            let Some(k) = c.data.keys().next().cloned() else {
                break;
            };
            if let Some((_, old)) = c.data.remove(&k) {
                c.data_bytes -= old.len();
            }
        }
        c.data_bytes += d.len();
        c.data.insert(key, (st, d.clone()));
    }
    Ok(d)
}

/// Write a file: an ordinary one, or one inside an archive (the archive is
/// rewritten with that entry replaced or added).
pub fn write_file(path: &Path, data: &[u8]) -> std::io::Result<()> {
    if let Some((archive, entry)) = split(path) {
        let p = provider_of(&archive).ok_or_else(|| io_err("not an archive fast can write"))?;
        p.write(&archive, &entry, data).map_err(io_err)?;
        forget(&archive);
        return Ok(());
    }
    std::fs::write(verbatim(path), data)
}

/// Every archive kind fast can create here: (extension, label).
pub fn kinds() -> Vec<Kind> {
    let mut out: Vec<Kind> = Vec::new();
    for p in providers() {
        for k in p.kinds() {
            if !out.iter().any(|x| x.ext == k.ext) {
                out.push(k);
            }
        }
    }
    out
}

/// Put `data` into the archive at `archive` as `entry`: a new archive of
/// the kind `ext`, or an entry added to an existing one.
pub fn save_into(archive: &Path, ext: &str, entry: &str, data: &[u8]) -> std::io::Result<()> {
    if is_archive(archive) {
        let p = provider_of(archive).unwrap();
        p.write(archive, entry, data).map_err(io_err)?;
    } else {
        let p = providers()
            .into_iter()
            .find(|p| p.kinds().iter().any(|k| k.ext == ext))
            .ok_or_else(|| io_err(format!("no archiver for .{ext}")))?;
        p.create(archive, ext, entry, data).map_err(io_err)?;
    }
    forget(archive);
    Ok(())
}

// ---------- the built-in provider: ZIP and tar ----------

const ZIP_EXTS: [&str; 7] = ["zip", "jar", "war", "apk", "nupkg", "vsix", "whl"];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Built {
    Zip,
    Tar,
    TarGz,
}

fn built_of(path: &Path) -> Option<Built> {
    let name = path.file_name()?.to_string_lossy().to_ascii_lowercase();
    if name.ends_with(".tar.gz") || name.ends_with(".tgz") {
        Some(Built::TarGz)
    } else if name.ends_with(".tar") {
        Some(Built::Tar)
    } else if ZIP_EXTS.iter().any(|e| name.ends_with(&format!(".{e}"))) {
        Some(Built::Zip)
    } else {
        None
    }
}

struct Builtin;
static BUILTIN: Builtin = Builtin;

fn unix(secs: i64) -> SystemTime {
    if secs >= 0 {
        UNIX_EPOCH + Duration::from_secs(secs as u64)
    } else {
        UNIX_EPOCH
    }
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn zip_time(t: zip::DateTime) -> SystemTime {
    let days = days_from_civil(t.year() as i64, t.month() as i64, t.day() as i64);
    unix(days * 86400 + t.hour() as i64 * 3600 + t.minute() as i64 * 60 + t.second() as i64)
}

fn zip_now() -> zip::DateTime {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let days = secs.div_euclid(86400);
    let rem = secs.rem_euclid(86400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    zip::DateTime::from_date_and_time(
        y.clamp(1980, 2107) as u16,
        m as u8,
        d as u8,
        (rem / 3600) as u8,
        (rem % 3600 / 60) as u8,
        (rem % 60) as u8,
    )
    .unwrap_or_default()
}

/// An entry name with `/` between folders, none at the ends.
fn zip_name(n: &str) -> String {
    n.replace('\\', "/").trim_matches('/').to_string()
}

fn open_zip(path: &Path) -> Result<zip::ZipArchive<std::fs::File>, String> {
    let f = std::fs::File::open(verbatim(path)).map_err(|e| e.to_string())?;
    zip::ZipArchive::new(f).map_err(|e| format!("not a readable ZIP archive: {e}"))
}

/// A gzipped tar unpacked once into a temporary file, reused while the
/// archive does not change.
fn tar_file(path: &Path, kind: Built) -> Result<std::fs::File, String> {
    if kind == Built::Tar {
        return std::fs::File::open(verbatim(path)).map_err(|e| e.to_string());
    }
    let (size, time) = stamp(path).ok_or("the archive cannot be read")?;
    let secs = time
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in path.to_string_lossy().to_lowercase().bytes() {
        h = (h ^ b as u64).wrapping_mul(0x100_0000_01b3);
    }
    let dir = std::env::temp_dir().join("fast-archive");
    let _ = std::fs::create_dir_all(&dir);
    let cached = dir.join(format!("{h:016x}-{size}-{secs}.tar"));
    if !cached.exists() {
        let f = std::fs::File::open(verbatim(path)).map_err(|e| e.to_string())?;
        let mut gz = flate2::read::GzDecoder::new(std::io::BufReader::new(f));
        let part = cached.with_extension("part");
        let mut out = std::fs::File::create(&part).map_err(|e| e.to_string())?;
        std::io::copy(&mut gz, &mut out).map_err(|e| format!("not a readable gzip file: {e}"))?;
        drop(out);
        std::fs::rename(&part, &cached).map_err(|e| e.to_string())?;
    }
    std::fs::File::open(&cached).map_err(|e| e.to_string())
}

fn tar_name(e: &tar::Entry<impl Read>) -> String {
    e.path()
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .unwrap_or_default()
        .trim_start_matches("./")
        .trim_matches('/')
        .to_string()
}

/// Rewrite an archive through a temporary file next to it, then replace it.
fn replace_with(
    path: &Path,
    make: impl FnOnce(&mut std::fs::File) -> Result<(), String>,
) -> Result<(), String> {
    let tmp = path.with_file_name(format!(
        ".{}.fast-tmp",
        path.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    ));
    let mut f = std::fs::File::create(verbatim(&tmp)).map_err(|e| e.to_string())?;
    if let Err(e) = make(&mut f) {
        drop(f);
        let _ = std::fs::remove_file(verbatim(&tmp));
        return Err(e);
    }
    f.sync_all().map_err(|e| e.to_string())?;
    drop(f);
    std::fs::rename(verbatim(&tmp), verbatim(path)).map_err(|e| e.to_string())
}

fn tar_header(entry: &str, len: usize) -> tar::Header {
    let mut h = tar::Header::new_gnu();
    let _ = h.set_path(entry);
    h.set_size(len as u64);
    h.set_mode(0o644);
    h.set_mtime(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0),
    );
    h.set_cksum();
    h
}

/// A tar with `entry` replaced or added, written to `out`.
fn tar_rewrite(
    src: Option<std::fs::File>,
    entry: &str,
    data: &[u8],
    out: impl Write,
) -> Result<(), String> {
    let mut b = tar::Builder::new(out);
    let mut replaced = false;
    if let Some(src) = src {
        let mut a = tar::Archive::new(src);
        for e in a.entries().map_err(|e| e.to_string())? {
            let e = e.map_err(|e| e.to_string())?;
            if tar_name(&e) == entry {
                b.append(&tar_header(entry, data.len()), data)
                    .map_err(|e| e.to_string())?;
                replaced = true;
            } else {
                let h = e.header().clone();
                b.append(&h, e).map_err(|e| e.to_string())?;
            }
        }
    }
    if !replaced {
        b.append(&tar_header(entry, data.len()), data)
            .map_err(|e| e.to_string())?;
    }
    b.into_inner()
        .map_err(|e| e.to_string())?
        .flush()
        .map_err(|e| e.to_string())
}

fn zip_options() -> zip::write::SimpleFileOptions {
    zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .last_modified_time(zip_now())
}

impl Provider for Builtin {
    fn handles(&self, path: &Path, head: &[u8]) -> bool {
        let Some(k) = built_of(path) else {
            return false;
        };
        if head.is_empty() {
            return true;
        }
        match k {
            Built::Zip => head.starts_with(b"PK\x03\x04") || head.starts_with(b"PK\x05\x06"),
            Built::TarGz => head.starts_with(&[0x1f, 0x8b]),
            Built::Tar => head.get(257..262) == Some(b"ustar") || head.len() < 512,
        }
    }

    fn list(&self, archive: &Path) -> Result<Vec<Item>, String> {
        match built_of(archive).ok_or("not a ZIP or tar archive")? {
            Built::Zip => {
                let mut z = open_zip(archive)?;
                let mut out = Vec::with_capacity(z.len());
                for i in 0..z.len() {
                    let f = z.by_index_raw(i).map_err(|e| e.to_string())?;
                    out.push(Item {
                        path: zip_name(f.name()),
                        size: f.size(),
                        dir: f.is_dir(),
                        modified: f.last_modified().map(zip_time),
                    });
                }
                Ok(out)
            }
            k => {
                let f = tar_file(archive, k)?;
                let mut a = tar::Archive::new(f);
                let mut out = Vec::new();
                for e in a.entries().map_err(|e| e.to_string())? {
                    let e = e.map_err(|e| format!("damaged tar archive: {e}"))?;
                    let path = tar_name(&e);
                    if path.is_empty() {
                        continue;
                    }
                    out.push(Item {
                        path,
                        size: e.size(),
                        dir: e.header().entry_type().is_dir(),
                        modified: e.header().mtime().ok().map(|s| unix(s as i64)),
                    });
                }
                Ok(out)
            }
        }
    }

    fn read(&self, archive: &Path, entry: &str) -> Result<Vec<u8>, String> {
        match built_of(archive).ok_or("not a ZIP or tar archive")? {
            Built::Zip => {
                let mut z = open_zip(archive)?;
                // By the normalized name: Windows tools write `docs\a.txt`.
                let i = (0..z.len())
                    .find(|&i| z.name_for_index(i).is_some_and(|n| zip_name(n) == entry))
                    .ok_or_else(|| format!("{entry} is not in the archive"))?;
                let mut f = z.by_index(i).map_err(|e| e.to_string())?;
                let mut out = Vec::with_capacity(f.size() as usize);
                f.read_to_end(&mut out).map_err(|e| e.to_string())?;
                Ok(out)
            }
            k => {
                // By offset: the index walk is cheap, the data is read once.
                let f = tar_file(archive, k)?;
                let mut a = tar::Archive::new(f);
                let mut found = None;
                for e in a.entries().map_err(|e| e.to_string())? {
                    let e = e.map_err(|e| e.to_string())?;
                    if tar_name(&e) == entry {
                        found = Some((e.raw_file_position(), e.size()));
                        break;
                    }
                }
                let (pos, size) = found.ok_or_else(|| format!("{entry} is not in the archive"))?;
                let mut f = a.into_inner();
                f.seek(SeekFrom::Start(pos)).map_err(|e| e.to_string())?;
                let mut out = vec![0u8; size as usize];
                f.read_exact(&mut out).map_err(|e| e.to_string())?;
                Ok(out)
            }
        }
    }

    fn write(&self, archive: &Path, entry: &str, data: &[u8]) -> Result<(), String> {
        match built_of(archive).ok_or("not a ZIP or tar archive")? {
            Built::Zip => {
                let mut z = open_zip(archive)?;
                replace_with(archive, |out| {
                    let mut w = zip::ZipWriter::new(out);
                    // Other entries are copied compressed as they are.
                    for i in 0..z.len() {
                        let f = z.by_index_raw(i).map_err(|e| e.to_string())?;
                        if zip_name(f.name()) == entry {
                            continue;
                        }
                        w.raw_copy_file(f).map_err(|e| e.to_string())?;
                    }
                    w.start_file(entry, zip_options())
                        .map_err(|e| e.to_string())?;
                    w.write_all(data).map_err(|e| e.to_string())?;
                    w.finish().map_err(|e| e.to_string())?;
                    Ok(())
                })
            }
            Built::Tar => {
                let src = std::fs::File::open(verbatim(archive)).map_err(|e| e.to_string())?;
                replace_with(archive, |out| tar_rewrite(Some(src), entry, data, out))
            }
            Built::TarGz => {
                let src = tar_file(archive, Built::TarGz)?;
                replace_with(archive, |out| {
                    let mut gz = flate2::write::GzEncoder::new(out, flate2::Compression::default());
                    tar_rewrite(Some(src), entry, data, &mut gz)?;
                    gz.finish().map_err(|e| e.to_string())?;
                    Ok(())
                })
            }
        }
    }

    fn kinds(&self) -> Vec<Kind> {
        vec![
            Kind {
                ext: "zip",
                label: "ZIP",
            },
            Kind {
                ext: "tar",
                label: "tar",
            },
            Kind {
                ext: "tar.gz",
                label: "tar.gz",
            },
        ]
    }

    fn create(&self, archive: &Path, kind: &str, entry: &str, data: &[u8]) -> Result<(), String> {
        replace_with(archive, |out| match kind {
            "zip" => {
                let mut w = zip::ZipWriter::new(out);
                w.start_file(entry, zip_options())
                    .map_err(|e| e.to_string())?;
                w.write_all(data).map_err(|e| e.to_string())?;
                w.finish().map_err(|e| e.to_string())?;
                Ok(())
            }
            "tar" => tar_rewrite(None, entry, data, out),
            "tar.gz" | "tgz" => {
                let mut gz = flate2::write::GzEncoder::new(out, flate2::Compression::default());
                tar_rewrite(None, entry, data, &mut gz)?;
                gz.finish().map_err(|e| e.to_string())?;
                Ok(())
            }
            _ => Err(format!("cannot make .{kind} archives")),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("fast-archive-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&d);
        d.join(name)
    }

    fn round_trip(ext: &str) {
        let a = tmp(&format!("t.{ext}"));
        let _ = std::fs::remove_file(&a);
        save_into(&a, ext, "docs/readme.md", b"# Hi").unwrap();
        assert!(is_archive(&a));
        save_into(&a, ext, "src/main.rs", b"fn main() {}").unwrap();
        // Through paths.
        let inner = a.join("docs").join("readme.md");
        assert_eq!(split(&inner), Some((a.clone(), "docs/readme.md".into())));
        assert_eq!(read_file(&inner).unwrap(), b"# Hi");
        write_file(&inner, "# Привет".as_bytes()).unwrap();
        assert_eq!(read_file(&inner).unwrap(), "# Привет".as_bytes());
        assert_eq!(
            read_file(&a.join("src").join("main.rs")).unwrap(),
            b"fn main() {}"
        );
        let top = children(&a).unwrap().unwrap();
        let names: Vec<(&str, bool)> = top.iter().map(|c| (c.name.as_str(), c.is_dir)).collect();
        assert_eq!(names, [("docs", true), ("src", true)]);
        let docs = children(&a.join("docs")).unwrap().unwrap();
        assert_eq!(docs[0].name, "readme.md");
        assert!(!docs[0].is_dir);
        assert!(docs[0].modified.is_some());
        assert!(
            children(a.parent().unwrap()).is_none(),
            "an ordinary folder"
        );
        assert!(read_file(&a.join("nope.txt")).is_err());
        assert!(exists(&inner) && exists(&a.join("docs")) && !exists(&a.join("nope.txt")));
    }

    #[test]
    fn zip() {
        round_trip("zip");
    }

    #[test]
    fn tar() {
        round_trip("tar");
    }

    #[test]
    fn tar_gz() {
        round_trip("tar.gz");
    }
}

#[cfg(test)]
mod windows_names {
    use super::*;

    #[test]
    fn backslashes_in_zip_names() {
        let a = std::env::temp_dir().join(format!("fast-archive-bs-{}.zip", std::process::id()));
        {
            let f = std::fs::File::create(&a).unwrap();
            let mut w = zip::ZipWriter::new(f);
            w.start_file(r"docs\history.md", zip_options()).unwrap();
            w.write_all(b"old").unwrap();
            w.finish().unwrap();
        }
        let inner = a.join("docs").join("history.md");
        assert_eq!(read_file(&inner).unwrap(), b"old");
        write_file(&inner, b"new").unwrap();
        assert_eq!(read_file(&inner).unwrap(), b"new");
        assert_eq!(index(&a).unwrap().len(), 1, "replaced, not added");
        let _ = std::fs::remove_file(&a);
    }
}
