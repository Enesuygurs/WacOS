//! Observador incremental de pasta via ReadDirectoryChangesW (substitui SHChangeNotifyRegister em pastas locais).
#![allow(dead_code)]

use std::collections::HashSet;
use std::ffi::c_void;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Storage::FileSystem::*;
use comum::windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use comum::windows::Win32::System::IO::{CancelIo, GetOverlappedResult, OVERLAPPED};
use comum::windows::Win32::System::Threading::{CreateEventW, ResetEvent, SetEvent, WaitForMultipleObjects, INFINITE};
use comum::windows::Win32::UI::WindowsAndMessaging::PostMessageW;
use comum::*;

use crate::base::*;
use crate::listing::{entry_from_find_data, is_network_path};

const MAX_PATCH_NAMES: usize = 128;
const BURST_DEBOUNCE: Duration = Duration::from_millis(80);
const BURST_MAX_WAIT: Duration = Duration::from_millis(400);

pub enum WatchMsg {
    Failed { gen: u32, folder: String },
    Patch {
        gen: u32,
        folder: String,
        updates: Vec<(String, Option<Entry>)>,
    },
    Rescan {
        gen: u32,
        folder: String,
    },
}

struct SendHandle(HANDLE);
unsafe impl Send for SendHandle {}

struct EventHandle(HANDLE);
unsafe impl Send for EventHandle {}
unsafe impl Sync for EventHandle {}
impl Drop for EventHandle {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

struct ComGuard;
impl Drop for ComGuard {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

struct WatchHandle {
    gen: u32,
    stop: Arc<EventHandle>,
    thread: Option<std::thread::JoinHandle<()>>,
}

static ACTIVE: Mutex<Option<WatchHandle>> = Mutex::new(None);
#[cfg(test)]
static WATCH_ARMED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
static GEN: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

pub fn current_gen() -> u32 {
    GEN.load(std::sync::atomic::Ordering::Relaxed)
}

pub fn stop() {
    GEN.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let prev = ACTIVE.lock().unwrap().take();
    if let Some(mut h) = prev {
        unsafe {
            let _ = SetEvent(h.stop.0);
        }
        // Não bloqueia a thread da UI aguardando t.join(); a thread drena o I/O e encerra sozinha.
        let _ = h.thread.take();
    }
}

#[cfg(test)]
pub fn stop_and_wait() {
    GEN.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let prev = ACTIVE.lock().unwrap().take();
    if let Some(mut h) = prev {
        unsafe {
            let _ = SetEvent(h.stop.0);
        }
        if let Some(t) = h.thread.take() {
            let _ = t.join();
        }
    }
}

/// Inicia observação incremental em `folder`. Retorna `None` se o diretório não puder ser aberto (caller cai no SHChangeNotify).
pub fn start(hwnd: HWND, folder: &str, show_hidden: bool, emblems: Vec<(String, u16)>) -> Option<u32> {
    stop();
    if hwnd.0.is_null() || folder.is_empty() {
        return None;
    }
    let fw = wz(folder);
    let dir_h = unsafe {
        CreateFileW(
            pc(&fw),
            FILE_LIST_DIRECTORY.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED,
            None,
        )
    }
    .ok()?;

    let stop_ev = match unsafe { CreateEventW(None, true, false, None) } {
        Ok(h) => Arc::new(EventHandle(h)),
        Err(_) => {
            unsafe {
                let _ = CloseHandle(dir_h);
            }
            return None;
        }
    };
    let gen = GEN.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
    let folder_s = folder.to_string();
    let hwnd_i = hwnd.0 as isize;
    let dir_send = SendHandle(dir_h);
    let stop_for_thread = Arc::clone(&stop_ev);

    let thread = std::thread::Builder::new()
        .name("finder-watch".into())
        .spawn(move || {
            watch_loop(hwnd_i, gen, folder_s, show_hidden, emblems, dir_send, stop_for_thread);
        })
        .ok();
    if thread.is_none() {
        unsafe {
            let _ = CloseHandle(dir_h);
        }
        return None;
    }
    *ACTIVE.lock().unwrap() = Some(WatchHandle { gen, stop: stop_ev, thread });
    Some(gen)
}

fn post(hwnd: isize, gen: u32, msg: WatchMsg) {
    let raw = Box::into_raw(Box::new(msg));
    unsafe {
        if PostMessageW(HWND(hwnd as *mut c_void), crate::WM_APP_WATCH, WPARAM(gen as usize), LPARAM(raw as isize)).is_err() {
            drop(Box::from_raw(raw));
        }
    }
}

fn stat_entry(folder: &str, name: &str, show_hidden: bool, emblems: &[(String, u16)], localize: bool) -> Option<Entry> {
    let pat = wz(&join(folder, name));
    let mut fd = WIN32_FIND_DATAW::default();
    unsafe {
        let h = FindFirstFileExW(pc(&pat), FindExInfoBasic, &mut fd as *mut _ as *mut c_void, FindExSearchNameMatch, None, FIND_FIRST_EX_FLAGS(0)).ok()?;
        let _ = FindClose(h);
        entry_from_find_data(folder, &fd, show_hidden, emblems, localize)
    }
}

fn parse_notifications(buf: &[u8], bytes: usize, names: &mut Vec<String>, seen: &mut HashSet<String>, rescan: &mut bool) {
    if bytes == 0 {
        *rescan = true;
        return;
    }
    let mut off = 0usize;
    while off + std::mem::size_of::<FILE_NOTIFY_INFORMATION>() <= bytes {
        let info: FILE_NOTIFY_INFORMATION = unsafe { std::ptr::read_unaligned(buf.as_ptr().add(off) as *const FILE_NOTIFY_INFORMATION) };
        let name_bytes = info.FileNameLength as usize;
        let name_off = off + 12; // offset_of!(FILE_NOTIFY_INFORMATION, FileName)
        if name_off + name_bytes <= bytes && name_bytes >= 2 {
            let u16_len = name_bytes / 2;
            let mut wname = Vec::with_capacity(u16_len);
            for k in 0..u16_len {
                let p = name_off + k * 2;
                wname.push(u16::from_le_bytes([buf[p], buf[p + 1]]));
            }
            let raw = String::from_utf16_lossy(&wname);
            let leaf = raw.rsplit('\\').next().unwrap_or(&raw);
            if !leaf.is_empty() && !*rescan {
                let key = leaf.to_lowercase();
                if seen.insert(key) {
                    names.push(leaf.to_string());
                    if names.len() > MAX_PATCH_NAMES {
                        *rescan = true;
                    }
                }
            }
        }
        if info.NextEntryOffset == 0 {
            break;
        }
        let next = off + info.NextEntryOffset as usize;
        if next <= off {
            break;
        }
        off = next;
    }
}

const FILTER: FILE_NOTIFY_CHANGE = FILE_NOTIFY_CHANGE(
    FILE_NOTIFY_CHANGE_FILE_NAME.0
        | FILE_NOTIFY_CHANGE_DIR_NAME.0
        | FILE_NOTIFY_CHANGE_ATTRIBUTES.0
        | FILE_NOTIFY_CHANGE_SIZE.0
        | FILE_NOTIFY_CHANGE_LAST_WRITE.0
        | FILE_NOTIFY_CHANGE_CREATION.0,
);

unsafe fn cancel_and_drain(dir: HANDLE, ov: &OVERLAPPED) {
    let _ = CancelIo(dir);
    let mut dummy = 0u32;
    let _ = GetOverlappedResult(dir, ov, &mut dummy, true);
}

fn issue_read(dir: HANDLE, buf: &mut [u32], ov: &mut OVERLAPPED) -> bool {
    unsafe {
        let ev = ov.hEvent;
        *ov = OVERLAPPED { hEvent: ev, ..Default::default() };
        let _ = ResetEvent(ev);
        let ok = ReadDirectoryChangesW(
            dir,
            buf.as_mut_ptr() as *mut c_void,
            (buf.len() * 4) as u32,
            false,
            FILTER,
            None,
            Some(ov as *mut OVERLAPPED),
            None,
        );
        ok.is_ok() || GetLastError() == ERROR_IO_PENDING
    }
}

fn watch_loop(
    hwnd: isize,
    gen: u32,
    folder: String,
    show_hidden: bool,
    emblems: Vec<(String, u16)>,
    dir_send: SendHandle,
    stop_handle: Arc<EventHandle>,
) {
    let _com = unsafe {
        let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        hr.is_ok().then_some(ComGuard)
    };
    let dir = dir_send.0;
    let stop_ev = stop_handle.0;
    let io_ev = match unsafe { CreateEventW(None, true, false, None) } {
        Ok(h) => h,
        Err(_) => {
            unsafe {
                let _ = CloseHandle(dir);
            }
            post(hwnd, gen, WatchMsg::Failed { gen, folder });
            return;
        }
    };
    let mut buf = vec![0u32; 16384]; // 64 KB alinhado em 4 bytes
    let mut ov = OVERLAPPED { hEvent: io_ev, ..Default::default() };
    let localize = !is_network_path(&folder);
    let mut pending = false;

    loop {
        if GEN.load(Ordering::Relaxed) != gen {
            break;
        }
        if !pending && !issue_read(dir, &mut buf, &mut ov) {
            break;
        }
        pending = false;
        #[cfg(test)]
        WATCH_ARMED.store(gen, Ordering::Release);
        let wait = unsafe { WaitForMultipleObjects(&[stop_ev, io_ev], false, INFINITE) };
        if wait != WAIT_EVENT(WAIT_OBJECT_0.0 + 1) {
            unsafe { cancel_and_drain(dir, &ov) };
            break;
        }
        let mut bytes = 0u32;
        if unsafe { GetOverlappedResult(dir, &ov, &mut bytes, false) }.is_err() {
            break;
        }

        let mut names = Vec::new();
        let mut seen = HashSet::new();
        let mut rescan = false;
        let byte_slice = unsafe { std::slice::from_raw_parts(buf.as_ptr() as *const u8, buf.len() * 4) };
        parse_notifications(byte_slice, bytes as usize, &mut names, &mut seen, &mut rescan);

        // Agrupa rajadas até pausar 80 ms ou atingir 400 ms
        let burst_start = Instant::now();
        let mut stopped = false;
        loop {
            if GEN.load(Ordering::Relaxed) != gen {
                stopped = true;
                break;
            }
            let left = BURST_MAX_WAIT.saturating_sub(burst_start.elapsed());
            if left.is_zero() {
                break;
            }
            if !issue_read(dir, &mut buf, &mut ov) {
                stopped = true;
                break;
            }
            let ms = BURST_DEBOUNCE.min(left).as_millis().max(1) as u32;
            let w2 = unsafe { WaitForMultipleObjects(&[stop_ev, io_ev], false, ms) };
            if w2 == WAIT_EVENT(WAIT_OBJECT_0.0 + 1) {
                let mut b2 = 0u32;
                if unsafe { GetOverlappedResult(dir, &ov, &mut b2, false) }.is_err() {
                    stopped = true;
                    break;
                }
                let bs2 = unsafe { std::slice::from_raw_parts(buf.as_ptr() as *const u8, buf.len() * 4) };
                parse_notifications(bs2, b2 as usize, &mut names, &mut seen, &mut rescan);
            } else if w2 == WAIT_TIMEOUT {
                // The next read is already armed. Do not cancel it at the debounce
                // boundary: a concurrent completion would discard a real change.
                pending = true;
                break;
            } else {
                unsafe { cancel_and_drain(dir, &ov) };
                stopped = true;
                break;
            }
        }
        if stopped || GEN.load(Ordering::Relaxed) != gen {
            break;
        }

        if rescan {
            post(hwnd, gen, WatchMsg::Rescan { gen, folder: folder.clone() });
        } else if !names.is_empty() {
            let mut updates = Vec::with_capacity(names.len());
            for n in names {
                if GEN.load(Ordering::Relaxed) != gen {
                    stopped = true;
                    break;
                }
                let e = stat_entry(&folder, &n, show_hidden, &emblems, localize);
                updates.push((n, e));
            }
            if stopped || GEN.load(Ordering::Relaxed) != gen {
                break;
            }
            post(hwnd, gen, WatchMsg::Patch { gen, folder: folder.clone(), updates });
        }
    }

    unsafe {
        if pending {
            cancel_and_drain(dir, &ov);
        }
        let _ = CloseHandle(io_ev);
        let _ = CloseHandle(dir);
    }
    // stop() advances the generation before signalling. Any other exit lost the watch.
    if current_gen() == gen {
        post(hwnd, gen, WatchMsg::Failed { gen, folder });
    }
}

// Search and tab changes stop the process-wide watcher too.
#[cfg(test)]
pub(crate) static TEST_LOCK: Mutex<()> = Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;
    use comum::windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use comum::windows::Win32::UI::WindowsAndMessaging::*;

    static TEST_MSGS: Mutex<Vec<WatchMsg>> = Mutex::new(Vec::new());

    unsafe extern "system" fn test_wnd_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        if m == crate::WM_APP_WATCH {
            let msg = *Box::from_raw(l.0 as *mut WatchMsg);
            TEST_MSGS.lock().unwrap().push(msg);
            return LRESULT(0);
        }
        DefWindowProcW(h, m, w, l)
    }

    #[test]
    fn incremental_create_modify_delete_produces_patches_and_stops_cleanly() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("wacos_watch_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        TEST_MSGS.lock().unwrap().clear();

        unsafe {
            let hi: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
            let cls = comum::windows::core::w!("WacosWatchTestWnd");
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(test_wnd_proc),
                hInstance: hi,
                lpszClassName: cls,
                ..Default::default()
            };
            RegisterClassExW(&wc);
            let hwnd = CreateWindowExW(Default::default(), cls, comum::windows::core::w!("t"), Default::default(), 0, 0, 10, 10, None, None, hi, None).unwrap();

            let dir_s = dir.to_string_lossy().to_string();
            let g = start(hwnd, &dir_s, false, Vec::new()).expect("watch start");
            assert!(g > 0);
            // File creation before the first overlapped read is armed is invisible to the watcher.
            let start = Instant::now();
            while WATCH_ARMED.load(Ordering::Acquire) != g {
                assert!(start.elapsed() < Duration::from_secs(3), "watch did not arm");
                std::thread::sleep(Duration::from_millis(2));
            }

            // create, modify, then delete after burst
            let f1 = dir.join("alpha.txt");
            std::fs::write(&f1, b"hello").unwrap();

            let pump_until = |pred: &dyn Fn(&[WatchMsg]) -> bool| {
                let t0 = Instant::now();
                while t0.elapsed() < Duration::from_secs(3) {
                    let mut msg = MSG::default();
                    while PeekMessageW(&mut msg, hwnd, 0, 0, PM_REMOVE).as_bool() {
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                    if pred(&TEST_MSGS.lock().unwrap()) {
                        return true;
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
                false
            };

            assert!(pump_until(&|msgs| !msgs.is_empty()), "expected create patch");
            {
                let msgs = TEST_MSGS.lock().unwrap();
                match &msgs[0] {
                    WatchMsg::Patch { updates, .. } => {
                        assert!(updates.iter().any(|(n, e)| n.eq_ignore_ascii_case("alpha.txt") && e.as_ref().is_some_and(|x| x.size == 5)));
                    }
                    WatchMsg::Failed { .. } | WatchMsg::Rescan { .. } => panic!("unexpected watch failure or rescan on create"),
                }
                drop(msgs);
            }

            TEST_MSGS.lock().unwrap().clear();
            std::fs::write(&f1, b"modified").unwrap();
            assert!(pump_until(&|msgs| msgs.iter().any(|msg| matches!(msg,
                WatchMsg::Patch { updates, .. } if updates.iter().any(|(name, entry)|
                    name == "alpha.txt" && entry.as_ref().is_some_and(|e| e.size == 8))
            ))), "expected modify patch");

            TEST_MSGS.lock().unwrap().clear();
            std::fs::remove_file(&f1).unwrap();
            assert!(pump_until(&|msgs| !msgs.is_empty()), "expected delete patch");
            {
                let msgs = TEST_MSGS.lock().unwrap();
                match &msgs[0] {
                    WatchMsg::Patch { updates, .. } => {
                        assert!(updates.iter().any(|(n, e)| n.eq_ignore_ascii_case("alpha.txt") && e.is_none()));
                    }
                    WatchMsg::Failed { .. } | WatchMsg::Rescan { .. } => panic!("unexpected watch failure or rescan on delete"),
                }
            }

            stop_and_wait();
            let _ = DestroyWindow(hwnd);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rapid_start_stop_under_churn_is_safe() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("wacos_watch_stress_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let dir_write = dir.clone();
        let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let done_w = Arc::clone(&done);
        let writer = std::thread::spawn(move || {
            let mut n = 0usize;
            while !done_w.load(Ordering::Relaxed) {
                let p = dir_write.join(format!("f_{}.txt", n % 8));
                let _ = std::fs::write(&p, n.to_string().as_bytes());
                n += 1;
                std::thread::sleep(Duration::from_millis(2));
            }
        });

        unsafe {
            let hi: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
            let cls = comum::windows::core::w!("WacosWatchStressWnd");
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(test_wnd_proc),
                hInstance: hi,
                lpszClassName: cls,
                ..Default::default()
            };
            RegisterClassExW(&wc);
            let hwnd = CreateWindowExW(Default::default(), cls, comum::windows::core::w!("s"), Default::default(), 0, 0, 10, 10, None, None, hi, None).unwrap();
            let dir_s = dir.to_string_lossy().to_string();

            for i in 0..40 {
                assert!(start(hwnd, &dir_s, false, Vec::new()).is_some());
                std::thread::sleep(Duration::from_millis(if i % 3 == 0 { 0 } else { 5 }));
                let mut msg = MSG::default();
                while PeekMessageW(&mut msg, hwnd, 0, 0, PM_REMOVE).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            stop_and_wait();
            let _ = DestroyWindow(hwnd);
        }

        done.store(true, Ordering::Relaxed);
        let _ = writer.join();
        TEST_MSGS.lock().unwrap().clear();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
