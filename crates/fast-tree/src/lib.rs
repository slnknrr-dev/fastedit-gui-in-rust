// SPDX-License-Identifier: AGPL-3.0-or-later
//! File tree: directory listing, git status, filtering by modified date.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use fast_core::path::verbatim;

// ---------- date filter ----------

/// "Modified between `from` and `to`", both ends included. Open ends match all.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DateFilter {
    pub from: Option<SystemTime>,
    pub to: Option<SystemTime>,
}

impl DateFilter {
    pub fn is_active(&self) -> bool {
        self.from.is_some() || self.to.is_some()
    }

    pub fn matches(&self, modified: SystemTime) -> bool {
        self.from.is_none_or(|f| modified >= f) && self.to.is_none_or(|t| modified <= t)
    }
}

/// Midnight UTC of a calendar date.
pub fn date(year: i32, month: u32, day: u32) -> SystemTime {
    // Days from 1970-01-01 (H. Hinnant's days_from_civil).
    let y = if month <= 2 { year - 1 } else { year } as i64;
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let m = month as i64;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + day as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    if days >= 0 {
        SystemTime::UNIX_EPOCH + Duration::from_secs(days as u64 * 86400)
    } else {
        SystemTime::UNIX_EPOCH - Duration::from_secs((-days) as u64 * 86400)
    }
}

// ---------- listing ----------

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
    pub modified: Option<SystemTime>,
}

/// Directories first, then files; names compared without case. `.git` is left out.
pub fn list_dir(dir: &Path) -> std::io::Result<Vec<Entry>> {
    let mut out: Vec<Entry> = std::fs::read_dir(verbatim(dir))?
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name() != ".git")
        .map(|e| {
            let meta = e.metadata().ok();
            Entry {
                name: e.file_name().to_string_lossy().into_owned(),
                // The path as shown: the listed folder plus the name.
                path: dir.join(e.file_name()),
                is_dir: meta.as_ref().is_some_and(|m| m.is_dir()),
                modified: meta.and_then(|m| m.modified().ok()),
            }
        })
        .collect();
    out.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    Ok(out)
}

/// Whether a directory holds a file that passes the filter. Scans at most
/// `budget` entries; directories for which `skip` is true are not entered.
pub fn has_match(
    dir: &Path,
    filter: &DateFilter,
    skip: &dyn Fn(&Path) -> bool,
    budget: &mut usize,
) -> bool {
    let Ok(entries) = list_dir(dir) else {
        return false;
    };
    for e in entries {
        if *budget == 0 {
            return true; // too big to tell: show it
        }
        *budget -= 1;
        if e.is_dir {
            if !skip(&e.path) && has_match(&e.path, filter, skip, budget) {
                return true;
            }
        } else if e.modified.is_some_and(|m| filter.matches(m)) {
            return true;
        }
    }
    false
}

// ---------- git ----------

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Status {
    Ignored,
    Untracked,
    Added,
    Deleted,
    Modified,
    Conflict,
}

impl Status {
    pub fn letter(self) -> char {
        match self {
            Status::Ignored => '!',
            Status::Untracked => 'U',
            Status::Added => 'A',
            Status::Deleted => 'D',
            Status::Modified => 'M',
            Status::Conflict => 'C',
        }
    }
}

/// The repository root that holds `start`, if any.
pub fn find_root(start: &Path) -> Option<PathBuf> {
    start
        .ancestors()
        .find(|p| verbatim(&p.join(".git")).exists())
        .map(Path::to_path_buf)
}

#[derive(Clone, Debug, Default)]
pub struct Git {
    pub root: PathBuf,
    pub branch: Option<String>,
    /// Path relative to the root with '/', its status, and whether it names a
    /// whole directory (untracked or ignored with everything inside).
    entries: Vec<(String, Status, bool)>,
}

fn code(c: u8) -> Option<Status> {
    Some(match c {
        b'M' | b'R' | b'C' | b'T' => Status::Modified,
        b'A' => Status::Added,
        b'D' => Status::Deleted,
        b'U' => Status::Conflict,
        b'?' => Status::Untracked,
        b'!' => Status::Ignored,
        _ => return None,
    })
}

impl Git {
    /// Parse `git status --porcelain=v1 -z --ignored` output.
    pub fn parse(root: &Path, porcelain_z: &[u8], branch: Option<String>) -> Git {
        let mut entries = Vec::new();
        let mut parts = porcelain_z.split(|&b| b == 0).filter(|p| !p.is_empty());
        while let Some(p) = parts.next() {
            if p.len() < 4 {
                continue;
            }
            let (x, y) = (p[0], p[1]);
            let path = String::from_utf8_lossy(&p[3..]).into_owned();
            if x == b'R' || x == b'C' {
                parts.next(); // the old name of a rename
            }
            let st =
                if x == b'U' || y == b'U' || (x == b'A' && y == b'A') || (x == b'D' && y == b'D') {
                    Some(Status::Conflict)
                } else if y != b' ' {
                    code(y)
                } else {
                    code(x)
                };
            if let Some(st) = st {
                let dir = path.ends_with('/');
                entries.push((path.trim_end_matches('/').to_string(), st, dir));
            }
        }
        Git {
            root: root.to_path_buf(),
            branch,
            entries,
        }
    }

    /// Run git in `root`. `None` when git is missing (or, in the secure
    /// build, not signed) or this is not a repository.
    pub fn load(root: &Path) -> Option<Git> {
        let mut cmd = std::process::Command::new(fast_core::program("git")?);
        cmd.arg("-C").arg(root).args([
            "status",
            "--porcelain=v1",
            "-z",
            "--ignored",
            "--untracked-files=normal",
        ]);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        let out = cmd.output().ok().filter(|o| o.status.success())?;
        Some(Git::parse(root, &out.stdout, read_branch(root)))
    }

    fn rel(&self, path: &Path) -> Option<String> {
        let r = path.strip_prefix(&self.root).ok()?;
        Some(r.to_string_lossy().replace('\\', "/"))
    }

    /// Status of a file, or the strongest status inside a directory.
    pub fn status(&self, path: &Path, is_dir: bool) -> Option<Status> {
        let rel = self.rel(path)?;
        let mut best: Option<Status> = None;
        for (p, st, whole_dir) in &self.entries {
            let hit = *p == rel
                || (*whole_dir
                    && rel.starts_with(p.as_str())
                    && rel.as_bytes().get(p.len()) == Some(&b'/'));
            if hit {
                return Some(*st);
            }
            let inside = is_dir
                && (rel.is_empty()
                    || (p.starts_with(rel.as_str()) && p.as_bytes().get(rel.len()) == Some(&b'/')));
            if inside && *st != Status::Ignored {
                best = best.max(Some(*st));
            }
        }
        best
    }
}

/// The checked-out branch from .git/HEAD, or the short commit when detached.
pub fn read_branch(root: &Path) -> Option<String> {
    let git = root.join(".git");
    let head_file = if verbatim(&git).is_file() {
        // a worktree: "gitdir: <path>"
        let s = std::fs::read_to_string(verbatim(&git)).ok()?;
        PathBuf::from(s.trim().strip_prefix("gitdir:")?.trim()).join("HEAD")
    } else {
        git.join("HEAD")
    };
    let head = std::fs::read_to_string(verbatim(&head_file)).ok()?;
    let head = head.trim();
    Some(match head.strip_prefix("ref: refs/heads/") {
        Some(b) => b.to_string(),
        None => head.chars().take(7).collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn date_filter() {
        let t = |s| SystemTime::UNIX_EPOCH + Duration::from_secs(s);
        let f = DateFilter {
            from: Some(t(10)),
            to: Some(t(20)),
        };
        assert!(f.matches(t(10)) && f.matches(t(20)));
        assert!(!f.matches(t(9)) && !f.matches(t(21)));
        assert!(DateFilter::default().matches(t(0)));
        assert!(!DateFilter::default().is_active());
    }

    #[test]
    fn calendar_dates() {
        assert_eq!(date(1970, 1, 1), SystemTime::UNIX_EPOCH);
        assert_eq!(
            date(2000, 3, 1)
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_secs(),
            951_868_800
        );
        assert_eq!(
            date(2026, 12, 5)
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_secs()
                / 86400,
            20_792
        );
    }

    #[test]
    fn git_status() {
        let root = Path::new("/r");
        let z = b" M src/app.rs\0A  new.txt\0R  b.txt\0a.txt\0?? notes/\0!! target/\0UU both.rs\0";
        let g = Git::parse(root, z, Some("main".into()));
        assert_eq!(
            g.status(Path::new("/r/src/app.rs"), false),
            Some(Status::Modified)
        );
        assert_eq!(g.status(Path::new("/r/src"), true), Some(Status::Modified));
        assert_eq!(
            g.status(Path::new("/r/new.txt"), false),
            Some(Status::Added)
        );
        assert_eq!(
            g.status(Path::new("/r/b.txt"), false),
            Some(Status::Modified)
        );
        assert_eq!(g.status(Path::new("/r/a.txt"), false), None);
        assert_eq!(
            g.status(Path::new("/r/notes/x/y.md"), false),
            Some(Status::Untracked)
        );
        assert_eq!(
            g.status(Path::new("/r/target/debug"), true),
            Some(Status::Ignored)
        );
        assert_eq!(
            g.status(Path::new("/r/both.rs"), false),
            Some(Status::Conflict)
        );
        assert_eq!(g.status(Path::new("/r/srcx"), true), None);
        assert_eq!(g.status(Path::new("/r"), true), Some(Status::Conflict));
    }

    #[test]
    fn listing_and_has_match() {
        let dir = std::env::temp_dir().join(format!("fast-tree-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("Sub/deep")).unwrap();
        std::fs::create_dir_all(dir.join(".git")).unwrap();
        std::fs::write(dir.join("b.txt"), "x").unwrap();
        std::fs::write(dir.join("A.txt"), "x").unwrap();
        std::fs::write(dir.join("Sub/deep/f.rs"), "x").unwrap();
        let names: Vec<String> = list_dir(&dir)
            .unwrap()
            .into_iter()
            .map(|e| e.name)
            .collect();
        assert_eq!(names, vec!["Sub", "A.txt", "b.txt"]);
        assert_eq!(find_root(&dir.join("Sub/deep")), Some(dir.clone()));
        let all = DateFilter {
            from: Some(date(2000, 1, 1)),
            to: None,
        };
        let none = DateFilter {
            from: Some(date(2999, 1, 1)),
            to: None,
        };
        assert!(has_match(&dir.join("Sub"), &all, &|_| false, &mut 1000));
        assert!(!has_match(&dir.join("Sub"), &none, &|_| false, &mut 1000));
        assert!(!has_match(
            &dir.join("Sub"),
            &all,
            &|p| p.ends_with("deep"),
            &mut 1000
        ));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
