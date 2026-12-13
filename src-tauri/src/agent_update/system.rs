//! Which of the system's packages put a program where it is, read from the
//! package managers' own records: nothing is run. Only the packages asked
//! about are looked for, but in Alpine's one record of them all.
use std::{
    fs,
    io::{BufRead, BufReader},
    path::Path,
};

/// The system's package managers whose packages Vela tells apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Manager {
    Apt,
    Dnf,
    /// An RPM system with no DNF to name.
    Rpm,
    Apk,
    Pacman,
}

/// The packages of Arch's own repositories that install a platform's CLI:
/// the others asked about are the AUR's.
const PACMAN_OFFICIAL: &[&str] = &["openai-codex"];

/// Whether `path`, with forward slashes, is where the system's packages put
/// programs and what they start.
pub(super) fn holds(path: &str) -> bool {
    ["/usr/bin/", "/bin/", "/usr/sbin/", "/sbin/", "/usr/lib"]
        .iter()
        .any(|dir| path.starts_with(dir))
}

/// `path` as a package may have recorded it: a system whose `/bin` is
/// `/usr/bin` keeps the older spelling of what an older package put there.
pub(super) fn spellings(path: &str) -> Vec<String> {
    let mut all = vec![path.to_owned()];
    for (merged, old) in [
        ("/usr/bin/", "/bin/"),
        ("/usr/sbin/", "/sbin/"),
        ("/usr/lib", "/lib"),
    ] {
        if let Some(rest) = path.strip_prefix(merged) {
            all.push(format!("{old}{rest}"));
        } else if let Some(rest) = path.strip_prefix(old) {
            all.push(format!("{merged}{rest}"));
        }
    }
    all
}

/// The package that holds one of `paths`, of those under `root` named in
/// `names` (dpkg's) or that `wanted` takes (pacman's and Alpine's), and
/// whose package it is.
pub(super) fn owner(
    root: &Path,
    paths: &[String],
    names: &[&str],
    wanted: impl Fn(&str) -> bool,
) -> Option<(Manager, String)> {
    if let Some(name) = dpkg(root, paths, names) {
        return Some((Manager::Apt, name));
    }
    if let Some(name) = pacman(root, paths, &wanted) {
        return Some((Manager::Pacman, name));
    }
    apk(root, paths, &wanted).map(|name| (Manager::Apk, name))
}

/// dpkg's list of the files of each package asked about, under its own name
/// or, for one of several architectures, `<name>:<arch>`.
fn dpkg(root: &Path, paths: &[String], names: &[&str]) -> Option<String> {
    let info = root.join("var/lib/dpkg/info");
    let lists: Vec<String> = fs::read_dir(&info)
        .ok()?
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|file| file.ends_with(".list"))
        .collect();
    for name in names {
        let of = |file: &&String| {
            let stem = file.trim_end_matches(".list");
            stem == *name
                || stem
                    .strip_prefix(name)
                    .is_some_and(|arch| arch.starts_with(':'))
        };
        for list in lists.iter().filter(of) {
            let Ok(file) = fs::File::open(info.join(list)) else {
                continue;
            };
            if BufReader::new(file)
                .lines()
                .map_while(|line| line.ok())
                .any(|line| paths.contains(&line))
            {
                return Some((*name).to_owned());
            }
        }
    }
    None
}

/// pacman's record of each package installed, `<name>-<version>-<release>`,
/// and the files after `%FILES%` in it, without their leading `/`.
fn pacman(root: &Path, paths: &[String], wanted: &impl Fn(&str) -> bool) -> Option<String> {
    let local = root.join("var/lib/pacman/local");
    let relative: Vec<&str> = paths.iter().map(|p| p.trim_start_matches('/')).collect();
    for entry in fs::read_dir(&local).ok()?.flatten() {
        let Ok(folder) = entry.file_name().into_string() else {
            continue;
        };
        let Some(name) = folder.rsplitn(3, '-').nth(2) else {
            continue;
        };
        if !wanted(name) {
            continue;
        }
        let Ok(files) = fs::read_to_string(entry.path().join("files")) else {
            continue;
        };
        let mut listed = false;
        for line in files.lines() {
            if line.starts_with('%') {
                listed = line == "%FILES%";
            } else if listed && relative.contains(&line) {
                return Some(name.to_owned());
            }
        }
    }
    None
}

/// Alpine's one record of every package: a paragraph each, its name after
/// `P:`, each folder after `F:` and the files in that folder after `R:`.
fn apk(root: &Path, paths: &[String], wanted: &impl Fn(&str) -> bool) -> Option<String> {
    let installed = fs::read_to_string(root.join("lib/apk/db/installed")).ok()?;
    let relative: Vec<&str> = paths.iter().map(|p| p.trim_start_matches('/')).collect();
    for paragraph in installed.split("\n\n") {
        let (mut name, mut folder) = (None, "");
        for line in paragraph.lines() {
            if let Some(value) = line.strip_prefix("P:") {
                name = Some(value);
            } else if let Some(value) = line.strip_prefix("F:") {
                folder = value;
            } else if let Some(file) = line.strip_prefix("R:") {
                let path = if folder.is_empty() {
                    file.to_owned()
                } else {
                    format!("{folder}/{file}")
                };
                if relative.contains(&path.as_str()) {
                    match name {
                        Some(name) if wanted(name) => return Some(name.to_owned()),
                        _ => break,
                    }
                }
            }
        }
    }
    None
}

/// An RPM system's manager, where no other package manager keeps records
/// under `root`: its database is not text, so its package is not told.
pub(super) fn rpm(root: &Path) -> Option<Manager> {
    let other = [
        "var/lib/dpkg/status",
        "var/lib/pacman/local",
        "lib/apk/db/installed",
    ]
    .iter()
    .any(|record| root.join(record).exists());
    let rpm = ["var/lib/rpm", "usr/lib/sysimage/rpm"]
        .iter()
        .any(|database| root.join(database).is_dir());
    if other || !rpm {
        return None;
    }
    let dnf = ["usr/bin/dnf", "usr/bin/dnf5"]
        .iter()
        .any(|program| root.join(program).exists());
    Some(if dnf { Manager::Dnf } else { Manager::Rpm })
}

/// Whether pacman's `package` is one of Arch's own, not the AUR's.
pub(super) fn official(package: &str) -> bool {
    PACMAN_OFFICIAL.contains(&package)
}
