//! Read-only ZIP index and selective extraction for the archive browser.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use comum::windows::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
    FILE_LIST_DIRECTORY, FILE_READ_ATTRIBUTES, FILE_SHARE_READ,
};
use comum::tr_pick;
use zip::ZipArchive;

const MAX_ENTRIES: usize = 150_000;
const MAX_PATH_BYTES: usize = 1024;
const MAX_DEPTH: usize = 64;
const PREVIEW_BYTES: u64 = 128 * 1024;

#[derive(Clone)]
pub struct Entry {
    pub path: PathBuf,
    pub directory: bool,
}

pub struct Archive {
    zip: ZipArchive<File>,
    files: BTreeMap<PathBuf, Option<usize>>,
    children: BTreeMap<PathBuf, Vec<Entry>>,
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn member_path(name: &str) -> Option<PathBuf> {
    let name = name.strip_suffix('/').unwrap_or(name);
    if name.len() > MAX_PATH_BYTES {
        return None;
    }
    let mut path = PathBuf::new();
    for (depth, part) in name.split('/').enumerate() {
        if depth == MAX_DEPTH
            || part.is_empty()
            || part.ends_with(['.', ' '])
            || part
                .chars()
                .any(|c| c.is_control() || "<>:\"\\|?*".contains(c))
        {
            return None;
        }
        let device = part.split('.').next()?.trim_end().to_ascii_uppercase();
        if matches!(
            device.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        ) || ["COM", "LPT"].iter().any(|prefix| {
            device.strip_prefix(prefix).is_some_and(|suffix| {
                matches!(
                    suffix,
                    "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                )
            })
        }) {
            return None;
        }
        path.push(part);
    }
    Some(path)
}

impl Archive {
    pub fn open(path: &Path) -> io::Result<Self> {
        let mut zip = ZipArchive::new(File::open(path)?)?;
        if zip.len() > MAX_ENTRIES {
            return Err(invalid("This ZIP contains too many entries."));
        }
        let mut files = BTreeMap::new();
        for index in 0..zip.len() {
            let entry = zip.by_index_raw(index)?;
            let Some(path) = member_path(entry.name()) else {
                continue;
            };
            if entry.is_symlink() {
                continue;
            }
            let value = (!entry.is_dir()).then_some(index);
            if let Some(previous) = files.insert(path.clone(), value) {
                if previous != value {
                    return Err(invalid("This ZIP contains conflicting names."));
                }
            }
            for parent in path
                .ancestors()
                .skip(1)
                .take_while(|p| !p.as_os_str().is_empty())
            {
                match files.entry(parent.to_path_buf()).or_insert(None) {
                    None => {}
                    Some(_) => return Err(invalid("A ZIP member is both a file and a folder.")),
                }
            }
            if files.len() > MAX_ENTRIES {
                return Err(invalid("This ZIP contains too many entries."));
            }
        }
        let mut children = BTreeMap::<PathBuf, Vec<Entry>>::new();
        for (path, index) in &files {
            if let Some(parent) = path.parent() {
                children
                    .entry(parent.to_path_buf())
                    .or_default()
                    .push(Entry {
                        path: path.clone(),
                        directory: index.is_none(),
                    });
            }
        }
        for entries in children.values_mut() {
            entries.sort_by_cached_key(|entry| {
                (
                    !entry.directory,
                    entry
                        .path
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .to_lowercase(),
                )
            });
        }
        Ok(Self {
            zip,
            files,
            children,
        })
    }

    pub fn list(&self, path: &Path) -> Vec<Entry> {
        self.children.get(path).cloned().unwrap_or_default()
    }

    pub fn preview(&mut self, path: &Path) -> io::Result<String> {
        let index = self
            .files
            .get(path)
            .copied()
            .flatten()
            .ok_or_else(|| invalid("Select a file to preview."))?;
        let entry = self.zip.by_index(index)?;
        let mut bytes = Vec::new();
        entry.take(PREVIEW_BYTES + 1).read_to_end(&mut bytes)?;
        let truncated = bytes.len() as u64 > PREVIEW_BYTES;
        bytes.truncate(PREVIEW_BYTES as usize);
        let mut text = if let Some(data) = bytes.strip_prefix(&[0xff, 0xfe]) {
            decode_utf16(data, u16::from_le_bytes)
        } else if let Some(data) = bytes.strip_prefix(&[0xfe, 0xff]) {
            decode_utf16(data, u16::from_be_bytes)
        } else {
            String::from_utf8_lossy(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes))
                .into_owned()
        };
        if text
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\r' | '\n' | '\t'))
        {
            return Err(invalid("Quick Look supports text files inside ZIPs."));
        }
        if truncated {
            text.push_str(&format!("\n\n[{}]", tr_pick("Prévia cortada", "Preview truncated")));
        }
        Ok(text)
    }

    pub fn extract(
        &mut self,
        current: &Path,
        selected: &[PathBuf],
        destination: &Path,
        cancelled: &AtomicBool,
    ) -> io::Result<PathBuf> {
        if selected.is_empty()
            || selected
                .iter()
                .any(|p| p.parent() != Some(current) || !self.files.contains_key(p))
        {
            return Err(invalid("Select entries from the current ZIP folder."));
        }
        let selected: std::collections::BTreeSet<_> =
            selected.iter().map(PathBuf::as_path).collect();
        let mut output = Output::new(destination)?;
        let mut buffer = vec![0; 64 * 1024];
        for (member, index) in &self.files {
            check_cancelled(cancelled)?;
            let Ok(relative) = member.strip_prefix(current) else {
                continue;
            };
            let Some(Component::Normal(first)) = relative.components().next() else {
                continue;
            };
            if !selected.contains(current.join(first).as_path()) {
                continue;
            }
            match index {
                None => output.directory(relative)?,
                Some(index) => {
                    let mut entry = self.zip.by_index(*index)?;
                    let mut file = output.create_file(relative)?;
                    let mut remaining = entry.size();
                    loop {
                        check_cancelled(cancelled)?;
                        let read = entry.read(&mut buffer)?;
                        if read == 0 {
                            break;
                        }
                        remaining = remaining.checked_sub(read as u64).ok_or_else(|| {
                            invalid("A ZIP entry did not match its declared size.")
                        })?;
                        file.write_all(&buffer[..read])?;
                    }
                    if remaining != 0 {
                        return Err(invalid("A ZIP entry did not match its declared size."));
                    }
                }
            }
        }
        check_cancelled(cancelled)?;
        output.complete = true;
        Ok(output.root.clone())
    }
}

/// nome da pasta criada na extração: "Arquivos extraídos", "Arquivos extraídos (2)"…
fn extraction_folder_name(number: usize) -> String {
    let name = tr_pick("Arquivos extraídos", "Extracted files");
    if number == 1 {
        name
    } else {
        format!("{name} ({number})")
    }
}

fn check_cancelled(cancelled: &AtomicBool) -> io::Result<()> {
    if cancelled.load(Ordering::Relaxed) {
        return Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "Extraction cancelled.",
        ));
    }
    Ok(())
}

fn decode_utf16(bytes: &[u8], read: fn([u8; 2]) -> u16) -> String {
    let units: Vec<_> = bytes
        .chunks_exact(2)
        .map(|pair| read([pair[0], pair[1]]))
        .collect();
    String::from_utf16_lossy(&units)
}

// Open each component without following its final link and deny write/delete sharing
// while it is in use. All ancestors stay pinned for the lifetime of the extraction.
fn pin_directory(path: &Path) -> io::Result<File> {
    let handle = File::options()
        .access_mode(FILE_LIST_DIRECTORY.0 | FILE_READ_ATTRIBUTES.0)
        .share_mode(FILE_SHARE_READ.0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path)?;
    let metadata = handle.metadata()?;
    if !metadata.is_dir() || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
        return Err(invalid("Choose a destination without links or junctions."));
    }
    Ok(handle)
}

struct Output {
    root: PathBuf,
    _ancestors: Vec<File>,
    directories: BTreeMap<PathBuf, File>,
    files: Vec<PathBuf>,
    complete: bool,
}

impl Output {
    fn new(destination: &Path) -> io::Result<Self> {
        if !destination.is_absolute() || destination.components().any(|c| c == Component::ParentDir)
        {
            return Err(invalid("Choose an absolute destination folder."));
        }
        let ancestors: Vec<_> = destination.ancestors().filter(|p| p.has_root()).collect();
        let pinned = ancestors
            .into_iter()
            .rev()
            .map(pin_directory)
            .collect::<io::Result<_>>()?;
        for number in 1..=1000 {
            let root = destination.join(extraction_folder_name(number));
            match fs::create_dir(&root) {
                Ok(()) => {
                    let handle = pin_directory(&root)?;
                    let directories = BTreeMap::from([(root.clone(), handle)]);
                    return Ok(Self {
                        root,
                        _ancestors: pinned,
                        directories,
                        files: Vec::new(),
                        complete: false,
                    });
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
        }
        Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "No free extraction folder name.",
        ))
    }

    fn directory(&mut self, relative: &Path) -> io::Result<()> {
        let mut current = self.root.clone();
        for part in relative {
            current.push(part);
            if !self.directories.contains_key(&current) {
                fs::create_dir(&current)?;
                let handle = pin_directory(&current)?;
                self.directories.insert(current.clone(), handle);
            }
        }
        Ok(())
    }

    fn create_file(&mut self, relative: &Path) -> io::Result<File> {
        self.directory(relative.parent().unwrap_or(Path::new("")))?;
        let path = self.root.join(relative);
        let file = File::options().write(true).create_new(true).open(&path)?;
        self.files.push(path);
        Ok(file)
    }
}

impl Drop for Output {
    fn drop(&mut self) {
        if self.complete {
            return;
        }
        for path in &self.files {
            let _ = fs::remove_file(path);
        }
        // Pop descendants before parents. Only remove directories this run created.
        while let Some((path, handle)) = self.directories.pop_last() {
            drop(handle);
            let _ = fs::remove_dir(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU32;
    use zip::write::SimpleFileOptions;

    struct Fixture(PathBuf);

    impl Fixture {
        fn new() -> Self {
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let root = std::env::temp_dir().join(format!(
                "wacos-zip-vfs-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&root).unwrap();
            Self(root)
        }

        fn archive(&self, entries: &[(&str, &[u8])]) -> Archive {
            let path = self.0.join("test.zip");
            let mut zip = zip::ZipWriter::new(File::create(&path).unwrap());
            for (name, data) in entries {
                if name.ends_with('/') {
                    zip.add_directory(*name, SimpleFileOptions::default())
                        .unwrap();
                } else {
                    zip.start_file(*name, SimpleFileOptions::default()).unwrap();
                    zip.write_all(data).unwrap();
                }
            }
            zip.finish().unwrap();
            Archive::open(&path).unwrap()
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn browses_implicit_folders_and_extracts_only_selected_members() {
        let fixture = Fixture::new();
        let mut zip = fixture.archive(&[
            ("photos/report.txt", b"report"),
            ("photos/other.txt", b"other"),
            ("empty/", b""),
            ("summary.txt", b"summary"),
        ]);
        let root = Path::new("");
        assert_eq!(zip.list(root).len(), 3);
        assert_eq!(zip.list(Path::new("photos")).len(), 2);
        let output = zip
            .extract(
                root,
                &["photos".into(), "empty".into()],
                &fixture.0,
                &AtomicBool::new(false),
            )
            .unwrap();
        assert_eq!(
            fs::read(output.join("photos/report.txt")).unwrap(),
            b"report"
        );
        assert!(output.join("empty").is_dir());
        assert!(!output.join("summary.txt").exists());
        let next = zip
            .extract(
                Path::new("photos"),
                &["photos/report.txt".into()],
                &fixture.0,
                &AtomicBool::new(false),
            )
            .unwrap();
        assert_ne!(next, output);
        assert_eq!(fs::read(next.join("report.txt")).unwrap(), b"report");
        assert!(!next.join("other.txt").exists());
    }

    #[test]
    fn preview_reads_only_the_prefix_and_rejects_binary_data() {
        let fixture = Fixture::new();
        let large = vec![b'a'; PREVIEW_BYTES as usize + 4096];
        let mut zip = fixture.archive(&[
            ("large.txt", &large),
            ("short.txt", b"Hello"),
            ("binary.bin", &[0, 1, 2]),
        ]);
        let text = zip.preview(Path::new("large.txt")).unwrap();
        assert_eq!(text.lines().next().unwrap().len(), PREVIEW_BYTES as usize);
        assert!(text.ends_with(&format!("[{}]", tr_pick("Prévia cortada", "Preview truncated"))));
        assert_eq!(zip.preview(Path::new("short.txt")).unwrap(), "Hello");
        assert!(zip.preview(Path::new("binary.bin")).is_err());
    }

    #[test]
    fn rejects_windows_path_aliases_and_rolls_back_case_conflicts() {
        for invalid in [
            "../x",
            "folder/../x",
            "C:/x",
            "a:stream",
            "/root",
            "NUL.txt",
            "lpt¹",
            "x. ",
            "dir//x",
        ] {
            assert!(member_path(invalid).is_none(), "{invalid}");
        }
        let fixture = Fixture::new();
        let mut zip = fixture.archive(&[("Report.txt", b"first"), ("report.txt", b"second")]);
        assert!(zip
            .extract(
                Path::new(""),
                &["Report.txt".into(), "report.txt".into()],
                &fixture.0,
                &AtomicBool::new(false),
            )
            .is_err());
        assert_eq!(fs::read_dir(&fixture.0).unwrap().count(), 1);
    }

    #[test]
    fn extraction_holds_destination_directories_against_rename() {
        let fixture = Fixture::new();
        let destination = fixture.0.join("destination");
        fs::create_dir(&destination).unwrap();
        let output = Output::new(&destination).unwrap();
        let moved = fixture.0.join("moved");
        assert!(fs::rename(&destination, &moved).is_err());
        assert!(fs::rename(&output.root, destination.join("moved output")).is_err());
        drop(output);
        fs::rename(&destination, &moved).unwrap();
    }

    #[test]
    fn cancellation_cleans_up_new_output_and_keeps_prior_output() {
        let fixture = Fixture::new();
        let prior = fixture.0.join(extraction_folder_name(1));
        fs::create_dir(&prior).unwrap();
        fs::write(prior.join("original.txt"), "keep").unwrap();
        let mut zip = fixture.archive(&[("other.txt", b"other")]);
        let error = zip
            .extract(
                Path::new(""),
                &["other.txt".into()],
                &fixture.0,
                &AtomicBool::new(true),
            )
            .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::Interrupted);
        assert_eq!(
            fs::read_to_string(prior.join("original.txt")).unwrap(),
            "keep"
        );
        assert!(!fixture.0.join(extraction_folder_name(2)).exists());
    }

    #[test]
    fn rejects_reparse_points_in_destination_ancestors() {
        use comum::windows::Win32::Foundation::ERROR_PRIVILEGE_NOT_HELD;
        use std::os::windows::fs::symlink_dir;

        let fixture = Fixture::new();
        let target = fixture.0.join("target");
        let link = fixture.0.join("link");
        fs::create_dir_all(target.join("nested")).unwrap();
        if let Err(error) = symlink_dir(&target, &link) {
            if error.raw_os_error() == Some(ERROR_PRIVILEGE_NOT_HELD.0 as i32) {
                eprintln!("Skipped directory symlink test because this account cannot create one.");
                return;
            }
            panic!("Could not create directory symlink: {error}");
        }
        let mut zip = fixture.archive(&[("report.txt", b"report")]);
        for destination in [&link, &link.join("nested")] {
            assert!(zip
                .extract(
                    Path::new(""),
                    &["report.txt".into()],
                    destination,
                    &AtomicBool::new(false)
                )
                .is_err());
        }
        assert_eq!(fs::read_dir(target.join("nested")).unwrap().count(), 0);
        fs::remove_dir(&link).unwrap();
    }
}
