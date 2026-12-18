use std::collections::hash_map::DefaultHasher;
use std::fs::{self, File, OpenOptions};
use std::hash::{Hash, Hasher};
use std::io::{Read, Write};
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use comum::windows::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS, FILE_ATTRIBUTE_RECALL_ON_OPEN,
};

use super::{Kind, Resultado};

// Give list/grid previews more slots while capping pixel data at 160 MiB.
const MAX_PIXELS: u32 = 1024;
const MAX_PATH_BYTES: usize = 128 * 1024;
static NEXT_TEMP: AtomicU32 = AtomicU32::new(0);

pub(super) struct Key<'a> {
    path: &'a str,
    requested_px: i32,
    modified: u64,
    size: u64,
}

impl<'a> Key<'a> {
    pub(super) fn new(path: &'a str, px: i32) -> Option<Self> {
        if !(1..=MAX_PIXELS as i32).contains(&px) || path.len() > MAX_PATH_BYTES {
            return None;
        }
        let meta = fs::metadata(path).ok()?;
        let recall = FILE_ATTRIBUTE_OFFLINE
            | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS
            | FILE_ATTRIBUTE_RECALL_ON_OPEN;
        if !meta.is_file() || meta.file_attributes() & recall.0 != 0 {
            return None;
        }
        Some(Self {
            path,
            requested_px: px,
            modified: meta.last_write_time(),
            size: meta.file_size(),
        })
    }

    fn header(&self) -> Vec<u8> {
        let mut header = Vec::with_capacity(28 + self.path.len());
        header.extend_from_slice(b"WTH1");
        header.extend_from_slice(&self.requested_px.to_le_bytes());
        header.extend_from_slice(&self.modified.to_le_bytes());
        header.extend_from_slice(&self.size.to_le_bytes());
        header.extend_from_slice(&(self.path.len() as u32).to_le_bytes());
        header.extend_from_slice(self.path.as_bytes());
        header
    }

    fn slot(&self, root: &Path) -> PathBuf {
        let cap = self.pixel_cap();
        let slots = match cap {
            128 => 1024,
            256 => 128,
            512 => 32,
            _ => 8,
        };
        let mut hasher = DefaultHasher::new();
        self.path.hash(&mut hasher);
        self.requested_px.hash(&mut hasher);
        root.join(format!("{}-{:03x}.thumb", cap, hasher.finish() % slots))
    }

    fn pixel_cap(&self) -> u32 {
        (self.requested_px.max(128) as u32).next_power_of_two()
    }

    pub(super) fn read(&self, root: &Path, gen: u32, key: &str) -> Option<Resultado> {
        let mut file = File::open(self.slot(root)).ok()?;
        let header = self.header();
        let mut actual = vec![0; header.len()];
        file.read_exact(&mut actual).ok()?;
        if actual != header {
            return None;
        }
        let mut dimensions = [0; 8];
        file.read_exact(&mut dimensions).ok()?;
        let w = u32::from_le_bytes(dimensions[..4].try_into().ok()?);
        let h = u32::from_le_bytes(dimensions[4..].try_into().ok()?);
        let len = pixel_bytes(w, h, self.pixel_cap())?;
        if file.metadata().ok()?.len() != (header.len() + dimensions.len() + len) as u64 {
            return None;
        }
        let mut bgra = vec![0; len];
        file.read_exact(&mut bgra).ok()?;
        Some(Resultado {
            gen,
            key: key.into(),
            w,
            h,
            bgra,
            kind: Kind::Image,
        })
    }

    pub(super) fn write(&self, root: &Path, image: &Resultado) -> std::io::Result<()> {
        if image.kind != Kind::Image
            || pixel_bytes(image.w, image.h, self.pixel_cap()) != Some(image.bgra.len())
        {
            return Ok(());
        }
        let Some(current) = Self::new(self.path, self.requested_px) else {
            return Ok(());
        };
        if (current.modified, current.size) != (self.modified, self.size) {
            return Ok(());
        }
        fs::create_dir_all(root)?;
        let sequence = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
        let temp = root.join(format!("{}.{}.tmp", std::process::id(), sequence));
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)?;
        let result = (|| {
            file.write_all(&self.header())?;
            file.write_all(&image.w.to_le_bytes())?;
            file.write_all(&image.h.to_le_bytes())?;
            file.write_all(&image.bgra)?;
            drop(file);
            fs::rename(&temp, self.slot(root))
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temp);
        }
        result
    }
}

fn pixel_bytes(w: u32, h: u32, cap: u32) -> Option<usize> {
    if (1..=cap).contains(&w) && (1..=cap).contains(&h) {
        Some((w * h * 4) as usize)
    } else {
        None
    }
}

pub(super) fn root() -> Option<PathBuf> {
    let local = std::env::var_os("LOCALAPPDATA")?;
    Some(
        PathBuf::from(local)
            .join("WacOS")
            .join("Finder")
            .join("thumbnail-cache-v1"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    struct Fixture(PathBuf);

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_file(self.0.join("original.jpg"));
            if let Ok(entries) = fs::read_dir(&self.0) {
                for entry in entries.flatten() {
                    let _ = fs::remove_file(entry.path());
                }
            }
            let _ = fs::remove_dir(&self.0);
        }
    }

    #[test]
    fn cache_validates_source_version_requested_size_and_complete_pixels() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let fixture = Fixture(
            std::env::temp_dir().join(format!("wacos-thumb-test-{}-{unique}", std::process::id())),
        );
        fs::create_dir(&fixture.0).unwrap();
        let path = fixture.0.join("original.jpg");
        fs::write(&path, b"original").unwrap();
        let modified = fs::metadata(&path).unwrap().modified().unwrap();
        let key = Key::new(path.to_str().unwrap(), 64).unwrap();
        let mut image = Resultado {
            gen: 1,
            key: "original".into(),
            w: 1,
            h: 1,
            bgra: vec![1, 2, 3, 255],
            kind: Kind::Image,
        };
        key.write(&fixture.0, &image).unwrap();
        image.bgra[0] = 4;
        key.write(&fixture.0, &image).unwrap();
        let hit = key.read(&fixture.0, 9, "new render key").unwrap();
        assert_eq!(
            (hit.gen, hit.key, hit.bgra),
            (9, "new render key".into(), image.bgra.clone())
        );
        let other_size = Key::new(path.to_str().unwrap(), 96).unwrap();
        assert!(other_size.read(&fixture.0, 9, "another size").is_none());

        File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(modified - Duration::from_secs(1))
            .unwrap();
        let new_modified = Key::new(path.to_str().unwrap(), 64).unwrap();
        assert!(new_modified
            .read(&fixture.0, 9, "another timestamp")
            .is_none());
        fs::write(&path, b"another length").unwrap();
        File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(modified)
            .unwrap();
        let new_length = Key::new(path.to_str().unwrap(), 64).unwrap();
        assert!(new_length.read(&fixture.0, 9, "another length").is_none());
        new_length.write(&fixture.0, &image).unwrap();
        let slot = new_length.slot(&fixture.0);
        let old_len = fs::metadata(&slot).unwrap().len();
        OpenOptions::new()
            .write(true)
            .open(slot)
            .unwrap()
            .set_len(old_len - 1)
            .unwrap();
        assert!(new_length.read(&fixture.0, 9, "truncated").is_none());
    }
}
