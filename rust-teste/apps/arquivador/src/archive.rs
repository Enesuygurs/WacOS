use flate2::{read::MultiGzDecoder, write::GzEncoder, Compression};
use sevenz_rust2::{
    ArchiveEntry, ArchiveReader, ArchiveWriter, EncoderConfiguration, EncoderMethod, Password,
};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use zip::{write::SimpleFileOptions, AesMode, CompressionMethod, ZipArchive, ZipWriter};

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Zip,
    Seven,
    Tgz,
    Tar,
}
impl Format {
    pub fn supports_password(self) -> bool {
        matches!(self, Self::Zip | Self::Seven)
    }
    pub const ALL: [Self; 4] = [Self::Zip, Self::Seven, Self::Tgz, Self::Tar];
    pub fn extension(self) -> &'static str {
        match self {
            Self::Zip => "zip",
            Self::Seven => "7z",
            Self::Tgz => "tar.gz",
            Self::Tar => "tar",
        }
    }
}

#[derive(Clone, Default)]
pub struct Entry {
    pub path: String,
    pub directory: bool,
    pub size: Option<u64>,
    pub packed: Option<u64>,
    pub modified: String,
    pub modified_time: Option<SystemTime>,
    pub encrypted: bool,
}

#[derive(Clone, Default)]
pub struct Progress {
    pub name: String,
    pub done: usize,
    pub total: usize,
    pub fraction: f32,
}

pub(super) fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "archive path or entry type")
}

pub(super) fn safe_name(name: &str) -> io::Result<String> {
    let name = name.replace('\\', "/");
    if name.starts_with('/') {
        return Err(invalid());
    }
    let parts: Vec<_> = name
        .trim_end_matches('/')
        .split('/')
        .filter(|p| *p != ".")
        .collect();
    for p in &parts {
        let root = p
            .split('.')
            .next()
            .unwrap_or("")
            .trim_end_matches(' ')
            .to_ascii_uppercase();
        let device = matches!(
            root.as_str(),
            "CON" | "NUL" | "AUX" | "PRN" | "CONIN$" | "CONOUT$"
        ) || root
            .strip_prefix("COM")
            .or_else(|| root.strip_prefix("LPT"))
            .is_some_and(|tail| {
                matches!(
                    tail,
                    "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                )
            });
        if *p == ".."
            || p.is_empty()
            || p.ends_with(['.', ' '])
            || device
            || p.chars().any(|c| c < ' ' || ":<>\"|?*".contains(c))
        {
            return Err(invalid());
        }
    }
    Ok(parts.join("/"))
}

pub(super) fn cancelled(cancel: &AtomicBool) -> io::Result<()> {
    if cancel.load(Ordering::Relaxed) {
        Err(io::Error::new(io::ErrorKind::Interrupted, "cancelled"))
    } else {
        Ok(())
    }
}

pub(super) struct Meter<'a> {
    source: &'a mut dyn Read,
    cancel: &'a AtomicBool,
    progress: Progress,
    size: u64,
    bytes: u64,
    last: std::time::Instant,
    emit: &'a dyn Fn(Progress),
}
impl Read for Meter<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        // Interrupted from Read would cause io::copy to retry forever.
        cancelled(self.cancel).map_err(io::Error::other)?;
        let limit = buf.len().min(64 * 1024);
        let n = self.source.read(&mut buf[..limit])?;
        self.bytes += n as u64;
        if self.last.elapsed().as_millis() >= 45 {
            self.last = std::time::Instant::now();
            self.progress.fraction = (self.bytes as f32 / self.size.max(1) as f32).min(1.0);
            (self.emit)(self.progress.clone());
        }
        Ok(n)
    }
}

pub(super) fn meter<'a>(
    source: &'a mut dyn Read,
    cancel: &'a AtomicBool,
    emit: &'a dyn Fn(Progress),
    name: &str,
    done: usize,
    total: usize,
    size: u64,
) -> Meter<'a> {
    let progress = Progress {
        name: name.into(),
        done,
        total,
        fraction: 0.0,
    };
    emit(progress.clone());
    Meter {
        source,
        cancel,
        progress,
        size,
        bytes: 0,
        last: std::time::Instant::now(),
        emit,
    }
}

fn system_time(ticks: u64) -> Option<comum::windows::Win32::Foundation::SYSTEMTIME> {
    use comum::windows::Win32::{
        Foundation::{FILETIME, SYSTEMTIME},
        System::Time::FileTimeToSystemTime,
    };
    let ft = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let mut time = SYSTEMTIME::default();
    unsafe { FileTimeToSystemTime(&ft, &mut time) }.ok()?;
    Some(time)
}

fn date(seconds: u64) -> String {
    seconds
        .checked_add(11_644_473_600)
        .and_then(|s| s.checked_mul(10_000_000))
        .and_then(system_time)
        .map(|time| format!("{:04}-{:02}-{:02}", time.wYear, time.wMonth, time.wDay))
        .unwrap_or_default()
}

fn unix_time(seconds: u64) -> Option<SystemTime> {
    UNIX_EPOCH.checked_add(Duration::from_secs(seconds))
}

fn filetime_to_time(ticks: u64) -> Option<SystemTime> {
    let epoch = 116_444_736_000_000_000u64;
    let delta = ticks.abs_diff(epoch);
    let elapsed =
        Duration::from_secs(delta / 10_000_000) + Duration::from_nanos(delta % 10_000_000 * 100);
    if ticks >= epoch {
        UNIX_EPOCH.checked_add(elapsed)
    } else {
        UNIX_EPOCH.checked_sub(elapsed)
    }
}

fn calendar_time(
    year: u16,
    month: u16,
    day: u16,
    hour: u16,
    minute: u16,
    second: u16,
) -> Option<SystemTime> {
    use comum::windows::Win32::{
        Foundation::{FILETIME, SYSTEMTIME},
        System::Time::SystemTimeToFileTime,
    };
    let fields = SYSTEMTIME {
        wYear: year,
        wMonth: month,
        wDay: day,
        wHour: hour,
        wMinute: minute,
        wSecond: second,
        ..Default::default()
    };
    let mut time = FILETIME::default();
    unsafe { SystemTimeToFileTime(&fields, &mut time) }.ok()?;
    filetime_to_time((time.dwHighDateTime as u64) << 32 | time.dwLowDateTime as u64)
}

fn parse_rar_time(value: &str) -> Option<SystemTime> {
    let part = |range: std::ops::Range<usize>| value.get(range).and_then(|s| s.parse::<u16>().ok());
    calendar_time(
        part(0..4)?,
        part(5..7)?,
        part(8..10)?,
        part(11..13).unwrap_or_default(),
        part(14..16).unwrap_or_default(),
        part(17..19).unwrap_or_default(),
    )
}

pub fn stem(path: &Path) -> String {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    if name.to_ascii_lowercase().ends_with(".tar.gz") {
        name[..name.len() - 7].to_owned()
    } else {
        path.file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    }
}

fn zip_entry(z: &zip::read::ZipFile<'_, File>) -> Result<Entry> {
    if z.is_symlink() {
        return Err(invalid().into());
    }
    Ok(Entry {
        path: safe_name(z.name())?,
        directory: z.is_dir(),
        size: Some(z.size()),
        packed: Some(z.compressed_size()),
        encrypted: z.encrypted(),
        modified_time: z.last_modified().and_then(|d| {
            calendar_time(
                d.year(),
                d.month() as u16,
                d.day() as u16,
                d.hour() as u16,
                d.minute() as u16,
                d.second() as u16,
            )
        }),
        modified: z
            .last_modified()
            .map(|d| format!("{:04}-{:02}-{:02}", d.year(), d.month(), d.day()))
            .unwrap_or_default(),
    })
}

fn seven_entry(item: &ArchiveEntry) -> Result<Entry> {
    if item.is_anti_item
        || item.windows_attributes & 0x400 != 0
        || (item.windows_attributes >> 16) & 0xf000 == 0xa000
    {
        return Err(invalid().into());
    }
    Ok(Entry {
        path: safe_name(&item.name)?,
        directory: item.is_directory,
        size: Some(item.size),
        packed: (item.compressed_size > 0).then_some(item.compressed_size),
        modified_time: if item.has_last_modified_date {
            filetime_to_time(u64::from(item.last_modified_date))
        } else {
            None
        },
        modified: if item.has_last_modified_date {
            u64::from(item.last_modified_date)
                .checked_div(10_000_000)
                .and_then(|n| n.checked_sub(11_644_473_600))
                .map(date)
                .unwrap_or_default()
        } else {
            String::new()
        },
        encrypted: false,
    })
}

pub(super) type Visitor<'a> = dyn FnMut(Entry, &mut dyn Read) -> Result<()> + 'a;

#[derive(Debug)]
pub struct PasswordError;
impl std::fmt::Display for PasswordError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("password required or incorrect")
    }
}
impl std::error::Error for PasswordError {}

#[derive(Debug)]
pub struct RarEncryptionUnavailable;
impl std::fmt::Display for RarEncryptionUnavailable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("encrypted RAR requires an external reader")
    }
}
impl std::error::Error for RarEncryptionUnavailable {}

pub fn password_error(error: &(dyn std::error::Error + 'static)) -> bool {
    let mut error = Some(error);
    while let Some(e) = error {
        if e.is::<PasswordError>()
            || matches!(
                e.downcast_ref::<zip::result::ZipError>(),
                Some(zip::result::ZipError::InvalidPassword)
            )
            || matches!(
                e.downcast_ref::<sevenz_rust2::Error>(),
                Some(
                    sevenz_rust2::Error::PasswordRequired
                        | sevenz_rust2::Error::MaybeBadPassword(_)
                )
            )
        {
            return true;
        }
        error = e.source();
    }
    false
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RarKind {
    Rar,
    Seven,
    Tar,
}

fn rar_tools() -> Vec<(RarKind, PathBuf)> {
    let mut tools = Vec::new();
    for (kind, names) in [
        (
            RarKind::Rar,
            &["WinRAR/UnRAR.exe", "WinRAR/Rar.exe", "WinRAR/WinRAR.exe"][..],
        ),
        (RarKind::Seven, &["7-Zip/7z.exe"][..]),
    ] {
        let path = names.iter().find_map(|name| {
            ["ProgramW6432", "ProgramFiles", "ProgramFiles(x86)"]
                .into_iter()
                .filter_map(std::env::var_os)
                .map(|p| PathBuf::from(p).join(name))
                .find(|p| p.is_absolute() && p.is_file())
        });
        if let Some(path) = path {
            tools.push((kind, path));
        }
    }
    if let Some(root) = std::env::var_os("SystemRoot") {
        let tar = PathBuf::from(root).join("System32/tar.exe");
        if tar.is_absolute() && tar.is_file() {
            tools.push((RarKind::Tar, tar));
        }
    }
    tools
}

fn run_rar<T>(
    program: &Path,
    kind: RarKind,
    args: &[&str],
    path: &Path,
    selector: Option<&str>,
    password: &str,
    cancel: &AtomicBool,
    read: impl FnOnce(&mut dyn Read) -> Result<T>,
) -> Result<T> {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    use std::time::Duration;
    cancelled(cancel)?;
    let path = std::path::absolute(path)?;
    let mut command = Command::new(program);
    command.args(args);
    let pass = if password.is_empty() {
        "-p-".into()
    } else {
        format!("-p{password}")
    };
    match kind {
        RarKind::Tar => {
            command.arg(format!("@{}", path.display()));
        }
        RarKind::Seven => {
            command.arg(pass);
            if let Some(name) = selector {
                command.arg(format!("-i!{name}"));
            }
            command.arg("--").arg(path);
        }
        RarKind::Rar => {
            command.args(["-cfg-", &pass, "--"]).arg(path);
            if let Some(name) = selector {
                command.arg(name);
            }
        }
    }
    let mut child = command
        .creation_flags(0x0800_0000)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let mut stdout = child.stdout.take().ok_or_else(invalid)?;
    let stderr = child.stderr.take().ok_or_else(invalid)?;
    std::thread::scope(|scope| {
        let errors = scope.spawn(|| {
            let mut diagnostic = Vec::new();
            let _ = stderr.take(65536).read_to_end(&mut diagnostic);
            diagnostic
        });
        let wait = scope.spawn(|| loop {
            if cancel.load(Ordering::Relaxed) {
                let _ = child.kill();
                return child.wait();
            }
            if let Some(status) = child.try_wait()? {
                return Ok(status);
            }
            std::thread::sleep(Duration::from_millis(25));
        });
        let result = read(&mut stdout);
        drop(stdout);
        let status = wait.join().map_err(|_| invalid())??;
        let diagnostic = errors.join().map_err(|_| invalid())?;
        cancelled(cancel)?;
        let message = String::from_utf8_lossy(&diagnostic).to_ascii_lowercase();
        if kind == RarKind::Rar && status.code() == Some(11)
            || kind == RarKind::Seven
                && (message.contains("wrong password")
                    || message.contains("encrypted archive")
                    || message.contains("password is incorrect"))
        {
            return Err(PasswordError.into());
        }
        if kind == RarKind::Tar && (message.contains("encrypt") || message.contains("passphrase")) {
            return Err(RarEncryptionUnavailable.into());
        }
        if !status.success() {
            return Err(io::Error::other("RAR reader failed").into());
        }
        result
    })
}

fn unrar_list(text: &str) -> Result<Vec<(String, Entry)>> {
    let mut columns = None;
    let mut items = Vec::new();
    for line in text.lines() {
        if line.starts_with("----------- ") {
            if columns.is_some() {
                return Ok(items);
            }
            // UnRAR versions use different widths for Size and Packed. Read
            // the ruler so spaces that belong to a filename remain intact.
            let mut fields = [(0usize, 0usize); 8];
            let mut pos = 0;
            let bytes = line.as_bytes();
            for field in &mut fields {
                while bytes.get(pos) == Some(&b' ') {
                    pos += 1;
                }
                let start = pos;
                while bytes.get(pos) == Some(&b'-') {
                    pos += 1;
                }
                if pos == start {
                    return Err(invalid().into());
                }
                *field = (start, pos);
            }
            if !line[pos..].trim().is_empty() {
                return Err(invalid().into());
            }
            columns = Some(fields);
            continue;
        }
        let Some(fields) = columns else {
            continue;
        };
        let row: Vec<_> = line.chars().collect();
        let col = |start, end| {
            row.get(start..end)
                .map(|s| s.iter().collect::<String>().trim().to_owned())
        };
        let attrs = col(1, 11).ok_or_else(invalid)?;
        let name: String = row.get(fields[7].0..).ok_or_else(invalid)?.iter().collect();
        let size = col(fields[1].0, fields[1].1)
            .and_then(|v| v.parse().ok())
            .ok_or_else(invalid)?;
        if attrs.starts_with('l') {
            return Err(invalid().into());
        }
        let entry = Entry {
            path: safe_name(&name)?,
            directory: attrs.contains('D') || attrs.starts_with('d'),
            size: Some(size),
            packed: col(fields[2].0, fields[2].1).and_then(|v| v.parse().ok()),
            modified: col(fields[4].0, fields[4].1).unwrap_or_default(),
            modified_time: col(fields[4].0, fields[5].1).and_then(|value| parse_rar_time(&value)),
            encrypted: line.starts_with('*'),
        };
        items.push((name, entry));
    }
    Err(invalid().into())
}

fn seven_list(text: &str) -> Result<Vec<(String, Entry)>> {
    text.replace("\r\n", "\n")
        .split("\n\n")
        .filter(|b| !b.trim().is_empty())
        .map(|block| {
            let mut p = std::collections::BTreeMap::new();
            for line in block.lines() {
                let (k, v) = line.split_once(" = ").ok_or_else(invalid)?;
                if p.insert(k, v).is_some() {
                    return Err(invalid().into());
                }
            }
            let name = *p.get("Path").ok_or_else(invalid)?;
            if ["Symbolic Link", "Hard Link", "Copy Link"]
                .iter()
                .any(|k| p.get(k).is_some_and(|v| !v.is_empty()))
                || p.get("Alternate Stream") == Some(&"+")
            {
                return Err(invalid().into());
            }
            Ok((
                name.into(),
                Entry {
                    path: safe_name(name)?,
                    directory: p.get("Folder") == Some(&"+"),
                    size: Some(p.get("Size").ok_or_else(invalid)?.parse()?),
                    packed: p.get("Packed Size").and_then(|n| n.parse().ok()),
                    modified_time: p.get("Modified").and_then(|value| parse_rar_time(value)),
                    modified: p
                        .get("Modified")
                        .and_then(|time| time.get(..10))
                        .unwrap_or_default()
                        .into(),
                    encrypted: p.get("Encrypted") == Some(&"+"),
                },
            ))
        })
        .collect()
}

fn visit_rar(
    path: &Path,
    password: &str,
    listing: bool,
    cancel: &AtomicBool,
    wants: &dyn Fn(&Entry) -> bool,
    visitor: &mut Visitor<'_>,
) -> Result<()> {
    let mut failure = None;
    for (kind, program) in rar_tools() {
        if kind == RarKind::Tar {
            return run_rar(
                &program,
                kind,
                &["-cf", "-"],
                path,
                None,
                "",
                cancel,
                |source| {
                    let mut tar = tar::Archive::new(source);
                    for item in tar.entries()? {
                        let mut item = item?;
                        cancelled(cancel)?;
                        let kind = item.header().entry_type();
                        if !kind.is_file() && !kind.is_dir() {
                            return Err(invalid().into());
                        }
                        let e = Entry {
                            path: safe_name(&item.path()?.to_string_lossy())?,
                            directory: kind.is_dir(),
                            size: Some(item.size()),
                            modified: item.header().mtime().ok().map(date).unwrap_or_default(),
                            modified_time: item.header().mtime().ok().and_then(unix_time),
                            ..Default::default()
                        };
                        if wants(&e) {
                            if listing {
                                visitor(e, &mut io::empty())?;
                            } else {
                                visitor(e, &mut item)?;
                            }
                        }
                    }
                    io::copy(&mut tar.into_inner(), &mut io::sink())?;
                    Ok(())
                },
            );
        }
        let args: &[&str] = if kind == RarKind::Rar {
            &["v", "-scu"]
        } else {
            &["l", "-ba", "-slt", "-sccUTF-8"]
        };
        let items = run_rar(
            &program,
            kind,
            args,
            path,
            None,
            password,
            cancel,
            |reader| {
                let mut bytes = Vec::new();
                reader.read_to_end(&mut bytes)?;
                Ok(bytes)
            },
        )
        .and_then(|bytes| {
            if kind == RarKind::Rar {
                let wide = bytes
                    .chunks_exact(2)
                    .map(|c| u16::from_le_bytes([c[0], c[1]]))
                    .collect::<Vec<_>>();
                unrar_list(&String::from_utf16(&wide)?)
            } else {
                seven_list(&String::from_utf8(bytes)?)
            }
        });
        let items = match items {
            Ok(items) => items,
            Err(error) if password_error(error.as_ref()) => return Err(error),
            Err(error) => {
                failure = Some(error);
                continue;
            }
        };
        for (raw, entry) in items {
            cancelled(cancel)?;
            if !wants(&entry) {
                continue;
            }
            if listing || entry.directory {
                visitor(entry, &mut io::empty())?;
                continue;
            }
            if entry.encrypted && password.is_empty() {
                return Err(PasswordError.into());
            }
            // An RAR command-line wildcard must never select additional entries.
            if kind == RarKind::Rar && raw.starts_with('@') {
                return Err(invalid().into());
            }
            let limit = entry.size.ok_or_else(invalid)?.saturating_add(1);
            let args: &[&str] = if kind == RarKind::Rar {
                &["p", "-inul"]
            } else {
                &["x", "-so", "-bsp0", "-bso0", "-spd"]
            };
            run_rar(
                &program,
                kind,
                args,
                path,
                Some(&raw),
                password,
                cancel,
                |reader| {
                    let mut bounded = reader.take(limit);
                    visitor(entry, &mut bounded)?;
                    if bounded.limit() != 1 {
                        return Err(invalid().into());
                    }
                    Ok(())
                },
            )?;
        }
        return Ok(());
    }
    Err(failure.unwrap_or_else(|| io::Error::new(io::ErrorKind::NotFound, "RAR reader").into()))
}

pub fn preview(
    path: &Path,
    name: &str,
    password: &str,
    cancel: &AtomicBool,
    emit: &dyn Fn(Progress),
) -> Result<PathBuf> {
    let root = std::env::temp_dir().join("WacOSArchivePreview");
    fs::create_dir_all(&root)?;
    if fs::symlink_metadata(&root)?.file_attributes() & 0x400 != 0 {
        return Err(invalid().into());
    }
    let dir = tempfile::tempdir_in(root)?;
    let filename = safe_name(name)?
        .rsplit('/')
        .next()
        .filter(|n| !n.is_empty())
        .ok_or_else(invalid)?
        .to_owned();
    let output = dir.path().join(filename);
    let mut found = false;
    visit(
        path,
        password,
        false,
        cancel,
        &|e| e.path == name && !e.directory,
        &mut |e, reader| {
            let mut file = OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(&output)?;
            io::copy(
                &mut meter(reader, cancel, emit, &e.path, 0, 1, e.size.unwrap_or(0)),
                &mut file,
            )?;
            found = true;
            Ok(())
        },
    )?;
    if !found {
        return Err(invalid().into());
    }
    cancelled(cancel)?;
    let _ = dir.keep();
    Ok(output)
}

pub fn check_password(path: &Path, name: &str, password: &str, cancel: &AtomicBool) -> Result<()> {
    visit(
        path,
        password,
        false,
        cancel,
        &|e| e.path == name && !e.directory,
        &mut |e, reader| {
            io::copy(
                &mut meter(reader, cancel, &|_| {}, name, 0, 1, e.size.unwrap_or(0)),
                &mut io::sink(),
            )?;
            Ok(())
        },
    )
}

pub fn input_size(path: &Path) -> Option<u64> {
    let meta = fs::symlink_metadata(path).ok()?;
    if meta.file_attributes() & 0x400 != 0 {
        return None;
    }
    if !meta.is_dir() {
        return Some(meta.len());
    }
    fs::read_dir(path).ok()?.try_fold(0u64, |sum, item| {
        sum.checked_add(input_size(&item.ok()?.path())?)
    })
}

pub(super) fn visit(
    path: &Path,
    password: &str,
    listing: bool,
    cancel: &AtomicBool,
    wants: &dyn Fn(&Entry) -> bool,
    visitor: &mut Visitor<'_>,
) -> Result<()> {
    let ext = path
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase();
    match ext.as_str() {
        "zip" => {
            let mut reader = ZipArchive::new(File::open(path)?)?;
            for i in 0..reader.len() {
                cancelled(cancel)?;
                let item = zip_entry(&reader.by_index_raw(i)?)?;
                if !wants(&item) {
                    continue;
                }
                if listing || item.directory {
                    visitor(item, &mut io::empty())?;
                } else {
                    let mut r = if item.encrypted {
                        reader.by_index_decrypt(i, password.as_bytes())?
                    } else {
                        reader.by_index(i)?
                    };
                    visitor(item, &mut r)?;
                }
            }
        }
        "7z" => {
            let mut reader = ArchiveReader::open(path, Password::from(password))?;
            if listing {
                for (i, source) in reader.archive().files.iter().enumerate() {
                    cancelled(cancel)?;
                    let mut item = seven_entry(source)?;
                    item.encrypted = reader.archive().is_file_encrypted(i);
                    if reader.archive().is_solid {
                        item.packed = None;
                    }
                    visitor(item, &mut io::empty())?;
                }
            } else {
                let mut failure = None;
                reader.for_each_entries(|source, r| {
                    let result = (|| {
                        cancelled(cancel)?;
                        let item = seven_entry(source)?;
                        if wants(&item) {
                            visitor(item, r)?;
                        } else {
                            let mut checked = meter(r, cancel, &|_| {}, "", 0, 0, 0);
                            io::copy(&mut checked, &mut io::sink())?;
                        }
                        Ok(())
                    })();
                    match result {
                        Ok(()) => Ok(true),
                        Err(error) => {
                            failure = Some(error);
                            Ok(false)
                        }
                    }
                })?;
                if let Some(error) = failure {
                    return Err(error);
                }
            }
        }
        "rar" => visit_rar(path, password, listing, cancel, wants, visitor)?,
        "tar" | "tgz" | "gz" => {
            let compressed = ext != "tar";
            let input = File::open(path)?;
            let bytes = input.metadata()?.len();
            let raw = ext == "gz"
                && !path
                    .to_string_lossy()
                    .to_ascii_lowercase()
                    .ends_with(".tar.gz");
            if raw {
                let mut input = MultiGzDecoder::new(input);
                let mut item = Entry {
                    path: safe_name(&stem(path))?,
                    packed: Some(bytes),
                    ..Entry::default()
                };
                item.modified_time = input
                    .header()
                    .filter(|h| h.mtime() != 0)
                    .and_then(|h| unix_time(h.mtime().into()));
                item.modified = input
                    .header()
                    .filter(|h| h.mtime() != 0)
                    .map(|h| date(h.mtime().into()))
                    .unwrap_or_default();
                if listing {
                    let quiet = |_| {};
                    let mut read = meter(&mut input, cancel, &quiet, "", 0, 0, 0);
                    item.size = Some(io::copy(&mut read, &mut io::sink())?);
                }
                if wants(&item) {
                    if listing {
                        visitor(item, &mut io::empty())?;
                    } else {
                        visitor(item, &mut input)?;
                    }
                }
            } else {
                let mut reader: Box<dyn Read> = if compressed {
                    Box::new(MultiGzDecoder::new(input))
                } else {
                    Box::new(input)
                };
                let quiet = |_| {};
                let read = meter(&mut reader, cancel, &quiet, "", 0, 0, bytes);
                let mut archive = tar::Archive::new(read);
                for entry in archive.entries()? {
                    let mut entry = entry?;
                    let kind = entry.header().entry_type();
                    if !kind.is_file() && !kind.is_dir() {
                        return Err(invalid().into());
                    }
                    let name = entry.path()?.to_string_lossy().into_owned();
                    let item = Entry {
                        path: safe_name(&name)?,
                        directory: kind.is_dir(),
                        size: Some(entry.size()),
                        packed: (!compressed).then_some(entry.size()),
                        modified: entry.header().mtime().ok().map(date).unwrap_or_default(),
                        modified_time: entry.header().mtime().ok().and_then(unix_time),
                        encrypted: false,
                    };
                    if wants(&item) {
                        visitor(item, &mut entry)?;
                    }
                }
                if compressed {
                    io::copy(&mut archive.into_inner(), &mut io::sink())?;
                }
            }
        }
        _ => return Err(invalid().into()),
    }
    Ok(())
}

pub fn list(path: &Path, password: &str, cancel: &AtomicBool) -> Result<Vec<Entry>> {
    let mut items = Vec::new();
    visit(path, password, true, cancel, &|_| true, &mut |item, _| {
        if !item.path.is_empty() {
            items.push(item);
        }
        Ok(())
    })?;
    Ok(items)
}

pub fn extract(
    path: &Path,
    destination: &Path,
    entries: &[Entry],
    selected: &[String],
    password: &str,
    cancel: &AtomicBool,
    emit: &dyn Fn(Progress),
) -> Result<PathBuf> {
    let wants = |item: &Entry| {
        !item.path.is_empty()
            && (selected.is_empty()
                || selected.iter().any(|p| {
                    item.path == *p
                        || item
                            .path
                            .strip_prefix(p)
                            .is_some_and(|tail| tail.starts_with('/'))
                }))
    };
    let total = entries.iter().filter(|e| wants(e)).count();
    let staging = tempfile::tempdir_in(destination)?;
    let payload = staging.path().join("payload");
    fs::create_dir(&payload)?;
    let mut done = 0;
    visit(
        path,
        password,
        false,
        cancel,
        &wants,
        &mut |item, reader| {
            let target = payload.join(&item.path);
            let mut reader = meter(
                reader,
                cancel,
                emit,
                &item.path,
                done,
                total,
                item.size.unwrap_or(0),
            );
            if item.directory {
                fs::create_dir_all(&target)?;
            } else {
                fs::create_dir_all(target.parent().ok_or_else(invalid)?)?;
                let mut file = OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(target)?;
                io::copy(&mut reader, &mut file)?;
            }
            done += 1;
            Ok(())
        },
    )?;
    cancelled(cancel)?;
    let roots = fs::read_dir(&payload)?.collect::<io::Result<Vec<_>>>()?;
    let (source, name, directory) = if let [only] = roots.as_slice() {
        (
            only.path(),
            only.file_name().to_string_lossy().into_owned(),
            only.file_type()?.is_dir(),
        )
    } else {
        (payload, stem(path), true)
    };
    let name = safe_name(&name)?;
    if name.is_empty() {
        return Err(invalid().into());
    }
    let name = Path::new(&name);
    let mut output = destination.join(name);
    // Windows rename through MoveFileW never replaces the destination, including in a race.
    use comum::windows::Win32::Storage::FileSystem::MoveFileW;
    use std::os::windows::ffi::OsStrExt;
    let wide = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
    let source = wide(&source);
    for suffix in 2u32.. {
        cancelled(cancel)?;
        let result = unsafe { MoveFileW(comum::pc(&source), comum::pc(&wide(&output))) };
        match result {
            Ok(()) => return Ok(output),
            Err(_) if output.exists() => {
                let base = if directory {
                    name.as_os_str()
                } else {
                    name.file_stem().unwrap_or_default()
                }
                .to_string_lossy();
                let ext = if directory { None } else { name.extension() }
                    .map(|s| format!(".{}", s.to_string_lossy()))
                    .unwrap_or_default();
                output = destination.join(format!("{base} {suffix}{ext}"));
            }
            Err(error) => return Err(error.into()),
        }
    }
    unreachable!()
}

pub(super) fn collect(
    path: PathBuf,
    name: String,
    items: &mut Vec<(PathBuf, Entry)>,
    cancel: &AtomicBool,
) -> Result<()> {
    cancelled(cancel)?;
    let meta = fs::symlink_metadata(&path)?;
    // Reject links and junctions so recursive creation cannot escape the selected directories.
    if meta.file_attributes() & 0x400 != 0 || !meta.is_dir() && !meta.is_file() {
        return Err(invalid().into());
    }
    let entry = Entry {
        path: name.clone(),
        directory: meta.is_dir(),
        size: Some(meta.len()),
        ..Entry::default()
    };
    if meta.is_dir() {
        items.push((path.clone(), entry));
        for child in fs::read_dir(&path)? {
            let child = child?;
            let name = safe_name(&format!(
                "{name}/{}",
                child.file_name().to_str().ok_or_else(invalid)?
            ))?;
            collect(child.path(), name, items, cancel)?;
        }
    } else {
        items.push((path, entry));
    }
    Ok(())
}

fn write_tar<W: Write>(
    writer: W,
    items: Vec<(PathBuf, Entry)>,
    cancel: &AtomicBool,
    emit: &dyn Fn(Progress),
) -> Result<W> {
    let mut writer = tar::Builder::new(writer);
    let total = items.len();
    for (i, (path, entry)) in items.into_iter().enumerate() {
        cancelled(cancel)?;
        if entry.directory {
            writer.append_dir(entry.path, path)?;
        } else {
            let mut file = File::open(path)?;
            let mut header = tar::Header::new_gnu();
            header.set_metadata(&file.metadata()?);
            writer.append_data(
                &mut header,
                &entry.path,
                meter(
                    &mut file,
                    cancel,
                    emit,
                    &entry.path,
                    i,
                    total,
                    entry.size.unwrap_or(0),
                ),
            )?;
        }
    }
    Ok(writer.into_inner()?)
}

pub fn create(
    paths: &[PathBuf],
    output: &Path,
    format: Format,
    level: usize,
    password: &str,
    unique: bool,
    cancel: &AtomicBool,
    emit: &dyn Fn(Progress),
) -> Result<PathBuf> {
    if !format.supports_password() && !password.is_empty() {
        return Err(invalid().into());
    }
    let mut items = Vec::new();
    let mut roots = std::collections::HashSet::new();
    for path in paths {
        let name = safe_name(
            path.file_name()
                .and_then(|s| s.to_str())
                .ok_or_else(invalid)?,
        )?;
        if !roots.insert(name.to_lowercase()) {
            return Err(invalid().into());
        }
        collect(path.clone(), name, &mut items, cancel)?;
    }
    let folder = output
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut tmp = tempfile::NamedTempFile::new_in(folder)?;
    let total = items.len();
    let level = [0, 1, 5, 9][level.min(3)];
    match format {
        Format::Zip => {
            let mut writer = ZipWriter::new(tmp.as_file_mut());
            for (i, (path, entry)) in items.into_iter().enumerate() {
                cancelled(cancel)?;
                let size = entry.size.unwrap_or(0);
                let mut opts = SimpleFileOptions::default()
                    .large_file(size >= u32::MAX as u64)
                    .compression_method(if level == 0 {
                        CompressionMethod::Stored
                    } else {
                        CompressionMethod::Deflated
                    })
                    .compression_level((level != 0).then_some(level as i64));
                let modified = fs::metadata(&path)?.last_write_time();
                if let Some(t) = system_time(modified) {
                    if let Ok(date) = zip::DateTime::from_date_and_time(
                        t.wYear,
                        t.wMonth as u8,
                        t.wDay as u8,
                        t.wHour as u8,
                        t.wMinute as u8,
                        t.wSecond as u8,
                    ) {
                        opts = opts.last_modified_time(date);
                    }
                }
                if entry.directory {
                    writer.add_directory(entry.path, opts)?;
                } else {
                    let opts = if password.is_empty() {
                        opts
                    } else {
                        opts.with_aes_encryption(AesMode::Aes256, password)
                    };
                    writer.start_file(&entry.path, opts)?;
                    io::copy(
                        &mut meter(
                            &mut File::open(path)?,
                            cancel,
                            emit,
                            &entry.path,
                            i,
                            total,
                            size,
                        ),
                        &mut writer,
                    )?;
                }
            }
            writer.finish()?;
        }
        Format::Seven => {
            let mut writer = ArchiveWriter::new(tmp.as_file_mut())?;
            let method = if level == 0 {
                EncoderMethod::COPY
            } else {
                EncoderMethod::LZMA2
            };
            let mut methods = Vec::new();
            if !password.is_empty() {
                methods.push(
                    sevenz_rust2::encoder_options::AesEncoderOptions::new(Password::from(password))
                        .into(),
                );
                writer.set_encrypt_header(true);
            }
            methods.push(if level == 0 {
                EncoderConfiguration::new(method)
            } else {
                sevenz_rust2::encoder_options::Lzma2Options::from_level(level).into()
            });
            writer.set_content_methods(methods);
            for (i, (path, entry)) in items.into_iter().enumerate() {
                cancelled(cancel)?;
                let item = ArchiveEntry::from_path(&path, entry.path.clone());
                if entry.directory {
                    writer.push_archive_entry::<io::Empty>(item, None)?;
                } else {
                    writer.push_archive_entry(
                        item,
                        Some(meter(
                            &mut File::open(path)?,
                            cancel,
                            emit,
                            &entry.path,
                            i,
                            total,
                            entry.size.unwrap_or(0),
                        )),
                    )?;
                }
            }
            writer.finish()?;
        }
        Format::Tgz => {
            write_tar(
                GzEncoder::new(tmp.as_file_mut(), Compression::new(level)),
                items,
                cancel,
                emit,
            )?
            .finish()?;
        }
        Format::Tar => {
            write_tar(tmp.as_file_mut(), items, cancel, emit)?;
        }
    }
    tmp.as_file_mut().flush()?;
    cancelled(cancel)?;
    let mut target = output.to_owned();
    for suffix in 2u32.. {
        match tmp.persist_noclobber(&target) {
            Ok(_) => return Ok(target),
            Err(error) if unique && error.error.kind() == io::ErrorKind::AlreadyExists => {
                tmp = error.file;
                target = folder.join(format!("{} {suffix}.{}", stem(output), format.extension()));
            }
            Err(error) => return Err(error.error.into()),
        }
    }
    unreachable!()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unrar_table_preserves_names_across_column_widths() -> Result<()> {
        for (ruler, row) in [
            ("----------- --------- --------- ----- ---------- -----  --------  ----",
             "*   ..A....        21        32 152%  2026-12-17 11:59  792422E2  "),
            ("----------- ---------- ---------- ----- ---------- -----  --------  ----",
             "*   ..A....         21         32 152%  2026-12-17 11:59  792422E2  "),
        ] {
            for name in ["hello.txt", "Документы и фото.txt", " leading space.txt"] {
                let listing = format!("header\r\n{ruler}\r\n{row}{name}\r\n{ruler}\r\n");
                let entries = unrar_list(&listing)?;
                assert_eq!(entries.len(), 1);
                let (raw, file) = &entries[0];
                assert_eq!(raw, name);
                assert_eq!(file.path, name);
                assert_eq!((file.size, file.packed), (Some(21), Some(32)));
                assert_eq!(file.modified, "2026-12-17");
                assert!(file.encrypted && file.modified_time.is_some());
            }
        }
        assert!(unrar_list("----------- ---------\n").is_err());
        Ok(())
    }

    #[test]
    fn round_trip_and_extract_selected() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let source = temp.path().join("source");
        fs::create_dir(&source)?;
        fs::write(source.join("данные.txt"), b"content")?;
        fs::write(source.join("other.txt"), b"other")?;
        fs::create_dir(source.join("empty"))?;
        let cancel = AtomicBool::new(false);
        for (format, password, level) in [
            (Format::Zip, "", 0),
            (Format::Zip, "p@ss", 2),
            (Format::Seven, "", 0),
            (Format::Seven, "p@ss", 2),
            (Format::Tgz, "", 2),
            (Format::Tar, "", 0),
        ] {
            let path = temp.path().join(format!(
                "case-{level}-{}.{}",
                password.len(),
                format.extension()
            ));
            let created = create(
                std::slice::from_ref(&source),
                &path,
                format,
                level,
                password,
                false,
                &cancel,
                &|_| {},
            )?;
            let items = list(&created, password, &cancel)?;
            assert_eq!(items.len(), 4);
            let dest = tempfile::tempdir_in(temp.path())?;
            if !password.is_empty() {
                let rejected = extract(
                    &created,
                    dest.path(),
                    &items,
                    &[],
                    "wrong",
                    &cancel,
                    &|_| {},
                );
                assert!(rejected.is_err());
                assert_eq!(fs::read_dir(dest.path())?.count(), 0);
            }
            let selected = vec!["source/данные.txt".into(), "source/empty".into()];
            let result = extract(
                &created,
                dest.path(),
                &items,
                &selected,
                password,
                &cancel,
                &|_| {},
            )?;
            assert_eq!(fs::read(result.join("данные.txt"))?, b"content");
            assert!(result.join("empty").is_dir());
            assert!(!result.join("other.txt").exists());
            let all = extract(
                &created,
                dest.path(),
                &items,
                &[],
                password,
                &cancel,
                &|_| {},
            )?;
            assert_ne!(all, result);
            assert_eq!(fs::read(all.join("other.txt"))?, b"other");
        }
        Ok(())
    }

    #[test]
    fn cancellation_keeps_destination_empty() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let source = temp.path().join("file.txt");
        fs::write(&source, vec![b'x'; 200_000])?;
        let zip = temp.path().join("archive.zip");
        let cancel = AtomicBool::new(false);
        let stop = |_| cancel.store(true, Ordering::Relaxed);
        assert!(create(
            std::slice::from_ref(&source),
            &zip,
            Format::Zip,
            2,
            "",
            false,
            &cancel,
            &stop
        )
        .is_err());
        assert!(!zip.exists());
        cancel.store(false, Ordering::Relaxed);
        create(&[source], &zip, Format::Zip, 2, "", false, &cancel, &|_| {})?;
        let entries = list(&zip, "", &cancel)?;
        let out = tempfile::tempdir_in(temp.path())?;
        assert!(extract(&zip, out.path(), &entries, &[], "", &cancel, &stop).is_err());
        assert_eq!(fs::read_dir(out.path())?.count(), 0);
        Ok(())
    }

    #[test]
    fn plain_gzip_has_one_file() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("notes.txt.gz");
        let mut writer = GzEncoder::new(File::create(&path)?, Compression::fast());
        writer.write_all(b"notes")?;
        writer.finish()?;
        let cancel = AtomicBool::new(false);
        let entries = list(&path, "", &cancel)?;
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].size, Some(5));
        let output = extract(&path, temp.path(), &entries, &[], "", &cancel, &|_| {})?;
        assert_eq!(fs::read(output)?, b"notes");
        Ok(())
    }

    #[test]
    fn rejects_windows_paths_that_escape_or_alias() {
        for name in [
            r"..\outside",
            "/absolute",
            "C:/file",
            "dir/file:stream",
            "dir/COM¹.txt",
            "a. ",
            "dir/../x",
        ] {
            assert!(safe_name(name).is_err(), "{name}");
        }
        assert_eq!(
            safe_name("./folder/данные.txt").unwrap(),
            "folder/данные.txt"
        );
    }
}
