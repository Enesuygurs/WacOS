use std::collections::HashMap;

use comum::windows::Win32::Graphics::Direct2D::ID2D1Bitmap;

const BUDGET: usize = 64 * 1024 * 1024;
const ENTRY_LIMIT: usize = 2048;

struct Entry {
    bitmap: ID2D1Bitmap,
    bytes: usize,
    used: u64,
}

#[derive(Default)]
pub struct GpuCache {
    entries: HashMap<String, Entry>,
    bytes: usize,
    clock: u64,
}

impl GpuCache {
    pub fn get(&mut self, key: &str) -> Option<ID2D1Bitmap> {
        let entry = self.entries.get_mut(key)?;
        self.clock += 1;
        entry.used = self.clock;
        Some(entry.bitmap.clone())
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn contains_key(&self, key: &str) -> bool {
        self.entries.contains_key(key)
    }

    pub fn keys(&self) -> impl Iterator<Item = &String> {
        self.entries.keys()
    }

    pub fn remove(&mut self, key: &str) {
        if let Some(entry) = self.entries.remove(key) {
            self.bytes -= entry.bytes;
        }
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.bytes = 0;
    }

    pub fn insert(&mut self, key: String, bitmap: ID2D1Bitmap, bytes: usize) {
        self.remove(&key);
        self.clock += 1;
        self.entries.insert(
            key,
            Entry {
                bitmap,
                bytes,
                used: self.clock,
            },
        );
        self.bytes += bytes;
    }

    pub fn evict_to_fit(&mut self, incoming: usize) -> Vec<String> {
        let mut evicted = Vec::new();
        while self.bytes + incoming > BUDGET || self.entries.len() >= ENTRY_LIMIT {
            let Some(key) = self
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.used)
                .map(|(key, _)| key.clone())
            else {
                break;
            };
            self.remove(&key);
            evicted.push(key);
        }
        evicted
    }

    pub fn fits(bytes: usize) -> bool {
        bytes <= BUDGET
    }
}
