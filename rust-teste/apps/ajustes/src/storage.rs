use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Direct2D::*;
use comum::windows::Win32::Graphics::Imaging::*;
use comum::windows::Win32::System::Com::*;
use comum::windows::Win32::UI::Shell::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

use crate::modelo::*;
use crate::paginas::*;
use crate::sistema::{self, Disk};
use crate::storage_cache::{self as cache, Snapshot, Snapshots};
use crate::storage_scan::{self as scan, CleanupKind, Scan, ScannedFile};
use crate::{ask_text, na_interface, open_uri, push, text_raw, window};

const STORAGE: &str = "Armazenamento";
const APPS: &str = "Aplicativos";
const LARGE: &str = "Arquivos Grandes";
const TEMP: &str = "Arquivos Temporários";
const RECOMMENDATIONS: &str = "Recomendações";
const COLORS: [u32; 5] = [0xE55654, 0xF5A638, 0xF4CD51, 0x8477BA, 0x878B96];
const LEGEND: [&str; 6] = [
    "Aplicativos e Jogos",
    "Documentos e Arquivos Pessoais",
    "Temporários e Cache",
    "Dados do Sistema",
    "Outros",
    "Espaço Livre",
];
const ERROR: &str = "Não foi possível concluir a operação.";
const WAIT: &str = "Analisando o armazenamento…";

#[derive(Default)]
struct State {
    drives: Option<Arc<Vec<Disk>>>,
    selected: String,
    scans: HashMap<String, Arc<Scan>>,
    summaries: Snapshots,
    pending: HashMap<String, u64>,
    next_scan: u64,
    busy: Option<String>,
    sense: Option<bool>,
}

impl State {
    fn update_drives(&mut self, drives: Arc<Vec<Disk>>) {
        let previous = self.drives.as_deref();
        self.pending.retain(|root, _| {
            previous
                .and_then(|disks| disks.iter().find(|disk| disk.root == *root))
                .is_some_and(|old| {
                    drives.iter().any(|new| {
                        new.root == old.root && new.serial == old.serial && new.total == old.total
                    })
                })
        });
        self.summaries.retain(|root, data| {
            drives
                .iter()
                .any(|disk| disk.root == *root && data.matches(disk))
        });
        self.scans
            .retain(|root, _| self.summaries.contains_key(root));
        if !drives.iter().any(|disk| disk.root == self.selected) {
            self.selected.clear();
        }
        self.drives = Some(drives);
    }

    fn install(&mut self, root: &str, scan: Arc<Scan>) {
        if let Some(disk) = self
            .drives
            .as_ref()
            .and_then(|drives| drives.iter().find(|disk| disk.root == root))
        {
            self.summaries
                .insert(root.into(), Snapshot::from_scan(disk, &scan));
            self.scans.insert(root.into(), scan);
        }
    }
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

pub fn is_page(title: &str) -> bool {
    matches!(title, STORAGE | APPS | LARGE | TEMP | RECOMMENDATIONS)
}

pub fn sense_changed(title: &str) -> bool {
    if title != STORAGE {
        return false;
    }
    let enabled = scan::storage_sense();
    STATE.with_borrow_mut(|state| state.sense.replace(enabled) != Some(enabled))
}

fn refresh() {
    if is_page(&crate::a().page.title) {
        crate::show_page();
        crate::redraw();
    }
}

pub fn open() {
    update_drives();
    push(STORAGE, Rc::new(page));
}

fn update_drives() -> Arc<Vec<Disk>> {
    let drives = Arc::new(sistema::disks());
    STATE.with_borrow_mut(|state| {
        if state.drives.is_none() && !crate::modo_foto() {
            state.summaries = cache::load();
        }
        state.update_drives(drives.clone());
    });
    drives
}

pub fn capture_pages(mut shot: impl FnMut(&str)) {
    let drives = Arc::new(sistema::disks());
    let apps = scan::applications();
    let scans: Vec<_> = drives
        .iter()
        .map(|drive| {
            (
                drive.root.clone(),
                Arc::new(scan::scan(&drive.root, apps.clone())),
            )
        })
        .collect();
    STATE.with_borrow_mut(|state| {
        state.update_drives(drives.clone());
        for (root, scan) in scans {
            state.install(&root, scan);
        }
    });
    push(STORAGE, Rc::new(page));
    shot("armazenamento");
    let root = STATE.with_borrow(|state| state.selected.clone());
    for (name, open) in [
        ("armazenamento-aplicativos", applications as fn(&str)),
        ("armazenamento-arquivos-grandes", open_large),
        ("armazenamento-temporarios", open_cleanup),
        ("armazenamento-recomendacoes", open_recommendations),
    ] {
        open(&root);
        shot(name);
        crate::go(-1);
    }
    for drive in drives.iter().filter(|drive| drive.root != root) {
        STATE.with_borrow_mut(|state| state.selected.clone_from(&drive.root));
        refresh();
        let letter = &drive.root[..1];
        shot(&format!("armazenamento-{letter}"));
        open_recommendations(&drive.root);
        shot(&format!("armazenamento-{letter}-recomendacoes"));
        crate::go(-1);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Request {
    Summary,
    Details,
    Refresh,
}

fn request(root: &str, mode: Request) {
    if crate::modo_foto() {
        return;
    }
    let ticket = STATE.with_borrow_mut(|state| {
        if state.pending.contains_key(root)
            || state.busy.as_deref() == Some(root)
            || !state
                .drives
                .as_ref()
                .is_some_and(|drives| drives.iter().any(|disk| disk.root == root))
        {
            return None;
        }
        let fresh = state.summaries.get(root).is_some_and(Snapshot::fresh);
        if fresh
            && (mode == Request::Summary
                || (mode == Request::Details && state.scans.contains_key(root)))
        {
            return None;
        }
        state.next_scan += 1;
        state.pending.insert(root.into(), state.next_scan);
        Some(state.next_scan)
    });
    let Some(ticket) = ticket else { return };
    let root = root.to_owned();
    std::thread::spawn(move || {
        let data = Arc::new(scan::scan(&root, scan::applications()));
        na_interface(Box::new(move || {
            let completed = STATE.with_borrow_mut(|state| {
                if state.pending.get(&root) != Some(&ticket) {
                    return None;
                }
                state.pending.remove(&root);
                state.install(&root, data);
                Some(state.summaries.clone())
            });
            if let Some(summaries) = completed {
                drop(cache::publish(summaries));
                refresh();
            }
        }));
    });
}

fn current(root: &str) -> Option<Arc<Scan>> {
    request(root, Request::Details);
    STATE.with_borrow(|state| state.scans.get(root).cloned())
}

fn summary(root: &str) -> Option<Snapshot> {
    request(root, Request::Summary);
    STATE.with_borrow(|state| state.summaries.get(root).cloned())
}

fn refresh_all() {
    if crate::modo_foto() || STATE.with_borrow(|state| state.busy.is_some()) {
        return;
    }
    for drive in update_drives().iter() {
        request(&drive.root, Request::Refresh);
    }
    refresh();
}

fn display_size(bytes: u64) -> String {
    if bytes >= 1_000_000_000 {
        size_txt(bytes)
    } else if bytes >= 1_000_000 {
        format!("{:.1} MB", bytes as f64 / 1e6)
    } else if bytes >= 1_000 {
        format!("{:.1} KB", bytes as f64 / 1e3)
    } else {
        format!("{bytes} B")
    }
}

fn optional_size(bytes: Option<u64>) -> String {
    bytes.map_or_else(|| "—".into(), display_size)
}

fn drive_card(drive: &Disk, selected: bool, data: Option<&Snapshot>) -> Row {
    let name = format!(
        "{} ({})",
        if drive.label.is_empty() {
            tr("Disco Local")
        } else {
            drive.label.clone()
        },
        &drive.root[..2]
    );
    let used = drive.total.saturating_sub(drive.free);
    let subtitle = format!(
        "{}{}{}",
        display_size(used),
        tr(" usados de "),
        display_size(drive.total)
    );
    let total = drive.total;
    let mut remaining = used;
    let mut segments = [0; 5];
    if let Some(data) = data {
        for (segment, measured) in segments.iter_mut().zip([
            data.apps_size,
            data.documents,
            data.temp_size,
            data.system_size(),
        ]) {
            *segment = measured.min(remaining);
            remaining -= *segment;
        }
    }
    segments[4] = remaining;
    let root = drive.root.clone();
    let mut row = custom(75.0, move |c, r| unsafe {
        if selected {
            let tint = Cor {
                a: 0.12,
                ..c.accent
            };
            fill_rr(
                c,
                rf(r.left + 2.0, r.top + 2.0, r.right - 2.0, r.bottom - 2.0),
                7.0,
                tint,
            );
            fill_rr(
                c,
                rf(r.left + 3.0, r.top + 11.0, r.left + 6.0, r.top + 29.0),
                1.5,
                c.accent,
            );
        }
        let left = r.left + 13.0;
        let right = r.right - 13.0;
        text_raw(
            c,
            &name,
            rf(left, r.top + 8.0, right, r.top + 28.0),
            &c.bold,
            if selected { c.accent } else { c.text },
        );
        text_raw(
            c,
            &subtitle,
            rf(left, r.top + 28.0, right, r.top + 46.0),
            &c.note,
            c.text2,
        );
        let bar = rf(left, r.top + 52.0, right, r.top + 65.0);
        fill_rr(c, bar, 4.0, free_color(c));
        let mut x = bar.left;
        for (bytes, color) in segments.into_iter().zip(COLORS) {
            let next = x + (bar.right - bar.left) * (bytes as f64 / total.max(1) as f64) as f32;
            if next > x {
                fill_rr(
                    c,
                    rf(x, bar.top, next.min(bar.right), bar.bottom),
                    2.0,
                    gg_rgb(color),
                );
                x = next;
            }
        }
    });
    row.click_at = Some(Rc::new(move |_, _| {
        STATE.with_borrow_mut(|state| state.selected.clone_from(&root));
        refresh();
    }));
    row
}

fn free_color(c: &Ctx) -> Cor {
    if c.dark {
        gg_rgb(0x48484D)
    } else {
        gg_rgb(0xDADBE0)
    }
}

pub fn linha() -> Row {
    Row {
        subpagina: Some(Subpagina { titulo: STORAGE.into(), montar: page, abrir: Some(open) }),
        ..link(STORAGE, open, 0xEDA2, C_GRAY)
    }
}

fn linha_sensor() -> Row {
    toggle(
        "Sensor de Armazenamento",
        || {
            let enabled = scan::storage_sense();
            STATE.with_borrow_mut(|state| state.sense = Some(enabled));
            enabled
        },
        |enabled| {
            if !crate::modo_foto() && !scan::set_storage_sense(enabled) {
                error();
            }
        },
        "",
    )
}

fn page() -> Page {
    if crate::indexando_busca() {
        return Page { groups: vec![g0(vec![linha_sensor()])], ..Default::default() };
    }
    let (drives, root, busy) = STATE.with_borrow_mut(|state| {
        let drives = state
            .drives
            .get_or_insert_with(|| Arc::new(sistema::disks()))
            .clone();
        if state.selected.is_empty() {
            let system = std::env::var_os("SystemRoot");
            let preferred = drives.iter().find(|drive| {
                system
                    .as_ref()
                    .is_some_and(|path| scan::on_drive(Path::new(path), &drive.root))
            });
            if let Some(drive) = preferred.or_else(|| drives.first()) {
                state.selected.clone_from(&drive.root);
            }
        }
        (drives, state.selected.clone(), state.busy.is_some())
    });
    let mut page = Page::default();
    if root.is_empty() {
        page.groups
            .push(plain(note(&tr("Nenhuma unidade fixa encontrada."))));
        return page;
    }
    let data = summary(&root);
    if !busy {
        page.groups
            .push(plain(buttons(vec![("Atualizar", f0(refresh_all))])));
    }
    for drive in drives.iter() {
        let cached = summary(&drive.root);
        page.groups.push(g0(vec![drive_card(
            drive,
            drive.root == root,
            cached.as_ref(),
        )]));
    }
    page.groups.push(plain(custom(58.0, |c, r| unsafe {
        let labels = LEGEND.map(tr);
        let mut x = r.left + 8.0;
        let mut y = r.top + 2.0;
        for (i, label) in labels.iter().enumerate() {
            let width = crate::text_width(label, &c.note) + 35.0;
            if x + width > r.right && x > r.left + 8.0 {
                x = r.left + 8.0;
                y += 18.0;
            }
            let color = COLORS
                .get(i)
                .map_or_else(|| free_color(c), |&rgb| gg_rgb(rgb));
            fill_rr(c, rf(x, y + 6.0, x + 8.0, y + 14.0), 4.0, color);
            text_raw(
                c,
                label,
                rf(x + 13.0, y, (x + width - 12.0).min(r.right), y + 20.0),
                &c.note,
                c.text2,
            );
            x += width;
        }
    })));
    let mut system = value_s(
        LEGEND[3],
        &optional_size(data.as_ref().map(|d| d.system_size())),
    );
    if let Some(data) = &data {
        let volume_is_system =
            std::env::var_os("SystemRoot").is_some_and(|p| scan::on_drive(Path::new(&p), &root));
        if volume_is_system {
            system.detail = format!(
                "{} {} · {} {} · {} {}",
                "Windows",
                display_size(data.windows),
                tr("Arquivo de Paginação"),
                display_size(data.pagefile),
                tr("Arquivo de Hibernação"),
                display_size(data.hibernation)
            );
        }
    }
    page.groups.push(g0(vec![
        nav(
            APPS,
            &root,
            applications,
            0xE71D,
            optional_size(data.as_ref().map(|d| d.apps_size)),
        ),
        nav(
            "Documentos e Arquivos Grandes",
            &root,
            open_large,
            0xE8A5,
            optional_size(data.as_ref().map(|d| d.documents)),
        ),
        nav(
            "Arquivos Temporários e Lixeira",
            &root,
            open_cleanup,
            0xE74D,
            optional_size(data.as_ref().map(|d| d.temp_size)),
        ),
        system,
    ]));
    let refreshing = STATE.with_borrow(|state| state.pending.contains_key(&root));
    if busy || data.is_none() || refreshing {
        page.groups.push(status(if busy {
            "Limpando o armazenamento…"
        } else {
            WAIT
        }));
    } else if data.as_ref().is_some_and(|data| data.partial) {
        page.groups.push(status(
            "A análise com tempo limitado retornou resultados parciais.",
        ));
    } else {
        page.groups
            .push(status("Os tamanhos por categoria são estimados."));
    }
    page.groups.push(g0(vec![
        linha_sensor(),
        nav(
            "Recomendações…",
            &root,
            open_recommendations,
            0xE946,
            String::new(),
        ),
    ]));
    page
}

fn status(label: &str) -> Group {
    plain(note(label))
}

fn nav(label: &str, root: &str, open: fn(&str), icon: u16, size: String) -> Row {
    let root = root.to_owned();
    link_v(
        label,
        move || open(&root),
        icon,
        C_GRAY,
        move || size.clone(),
    )
}

pub(crate) fn confirm(label: &str, prompt: &str) -> bool {
    if crate::modo_foto() {
        return false;
    }
    unsafe {
        MessageBoxW(
            window(),
            pc(&wz(&tr(prompt))),
            pc(&wz(&tr(label))),
            MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2,
        ) == IDYES
    }
}

fn error() {
    if !crate::modo_foto() {
        unsafe {
            MessageBoxW(
                window(),
                pc(&wz(&tr(ERROR))),
                pc(&wz(&tr(STORAGE))),
                MB_OK | MB_ICONWARNING,
            )
        };
    }
}

fn launch_uninstall(command: &str) -> bool {
    let command = command.trim_start();
    let (exe, args) = if let Some(quoted) = command.strip_prefix('"') {
        let Some((exe, args)) = quoted.split_once('"') else {
            return false;
        };
        (exe, args.trim_start())
    } else {
        let lower = command.to_ascii_lowercase();
        let executable_end = lower
            .match_indices(".exe")
            .map(|(i, _)| i + 4)
            .find(|&i| command[i..].chars().next().is_none_or(char::is_whitespace));
        let end = executable_end
            .unwrap_or_else(|| command.find(char::is_whitespace).unwrap_or(command.len()));
        (&command[..end], command[end..].trim_start())
    };
    !exe.is_empty() && shell_open(exe, Some(args))
}

fn open_folder(path: &Path) -> bool {
    let finder = Path::new(&bin_dir()).join(nomes::EXE_FINDER);
    if finder.is_file() && std::process::Command::new(finder).arg(path).spawn().is_ok() {
        return true;
    }
    shell_open("explorer.exe", Some(&format!("\"{}\"", path.display())))
}

fn reveal(path: &Path) -> bool {
    let finder = Path::new(&bin_dir()).join(nomes::EXE_FINDER);
    if let (Some(dir), Some(name)) = (path.parent(), path.file_name()) {
        let mut select = std::ffi::OsString::from("--selecionar=");
        select.push(name);
        if finder.is_file()
            && std::process::Command::new(finder)
                .arg(dir)
                .arg(select)
                .spawn()
                .is_ok()
        {
            return true;
        }
    }
    unsafe {
        let mut item = std::ptr::null_mut();
        if SHParseDisplayName(pc(&scan::wide(path)), None, &mut item, 0, None).is_err() {
            return false;
        }
        let ok = SHOpenFolderAndSelectItems(item, None, 0).is_ok();
        CoTaskMemFree(Some(item.cast()));
        ok
    }
}

fn app_icon(source: &(String, i32)) -> Option<ID2D1Bitmap> {
    let source = source.clone();
    crate::bitmap_cached(
        format!("storage-icon:{}|{}", source.0, source.1),
        move || unsafe {
            let mut handle = HICON::default();
            if ExtractIconExW(pc(&wz(&source.0)), source.1, None, Some(&mut handle), 1) != 1
                || handle.is_invalid()
            {
                return None;
            }
            let image = (|| {
                let factory: IWICImagingFactory =
                    CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
                let bitmap = factory.CreateBitmapFromHICON(handle).ok()?;
                let converter = factory.CreateFormatConverter().ok()?;
                converter
                    .Initialize(
                        &bitmap,
                        &GUID_WICPixelFormat32bppPBGRA,
                        WICBitmapDitherTypeNone,
                        None,
                        0.0,
                        WICBitmapPaletteTypeCustom,
                    )
                    .ok()?;
                let mut pixels = vec![0; 16 * 16 * 4];
                let scaler = factory.CreateBitmapScaler().ok()?;
                scaler
                    .Initialize(&converter, 16, 16, WICBitmapInterpolationModeFant)
                    .ok()?;
                scaler
                    .CopyPixels(std::ptr::null(), 16 * 4, &mut pixels)
                    .ok()?;
                Some(pixels)
            })();
            let _ = DestroyIcon(handle);
            image.map(|pixels| (16, 16, pixels))
        },
    )
}

fn item_buttons(actions: Vec<(&str, F0)>) -> Row {
    Row {
        no_line: true,
        ..buttons(actions)
    }
}

fn item_info(name: String, detail: String, size: String, icon: Option<(String, i32)>) -> Row {
    let height = if detail.is_empty() { 30.0 } else { 46.0 };
    custom(height, move |c, r| unsafe {
        let mut x = r.left + 12.0;
        if let Some(icon) = &icon {
            if let Some(bitmap) = app_icon(icon) {
                c.rt.DrawBitmap(
                    &bitmap,
                    Some(&rf(x, r.top + 9.0, x + 18.0, r.top + 27.0)),
                    1.0,
                    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                    None,
                );
                x += 25.0;
            }
        }
        let right = r.right - 12.0;
        let size_left = right - crate::text_width(&size, &c.note) - 3.0;
        text_raw(
            c,
            &name,
            rf(x, r.top + 5.0, size_left - 12.0, r.top + 29.0),
            &c.bold,
            c.text,
        );
        text_raw(
            c,
            &size,
            rf(size_left, r.top + 5.0, right, r.top + 29.0),
            &c.note,
            c.text2,
        );
        text_raw(
            c,
            &detail,
            rf(x, r.top + 25.0, right, r.top + 45.0),
            &c.note,
            c.text2,
        );
    })
}

fn applications(root: &str) {
    let root = root.to_owned();
    let query = Rc::new(RefCell::new(String::new()));
    push(
        APPS,
        Rc::new(move || {
            let mut page = Page::default();
            let saved = query.clone();
            let filter = query.borrow().clone();
            let filter_label = if filter.is_empty() {
                tr("Buscar Aplicativos…")
            } else {
                filter.clone()
            };
            let mut search = custom(35.0, move |c, r| {
                text_raw(
                    c,
                    &filter_label,
                    rf(r.left + 12.0, r.top, r.right - 12.0, r.bottom),
                    &c.body,
                    c.accent,
                );
            });
            search.click_at = Some(Rc::new(move |_, _| {
                let target = saved.clone();
                let previous = saved.borrow().clone();
                ask_text(
                    "Buscar Aplicativos…",
                    "",
                    "Buscar",
                    false,
                    Rc::new(move |value| {
                        *target.borrow_mut() = value;
                        refresh();
                    }),
                    &previous,
                );
            }));
            page.groups.push(g0(vec![search]));
            let Some(data) = current(&root) else {
                page.groups.push(status(WAIT));
                return page;
            };
            let filter = filter.trim().to_lowercase();
            for app in data
                .apps
                .iter()
                .filter(|app| app.name.to_lowercase().contains(&filter))
            {
                let mut actions = Vec::new();
                if let Some(path) = app.folder.clone() {
                    actions.push((
                        "Abrir Pasta",
                        f0(move || {
                            if !crate::modo_foto() && !open_folder(&path) {
                                error();
                            }
                        }),
                    ));
                }
                if !app.uninstall.is_empty() {
                    let command = app.uninstall.clone();
                    actions.push((
                        "Desinstalar",
                        f0(move || {
                            if confirm(
                                "Desinstalar",
                                "Deseja abrir o desinstalador deste aplicativo?",
                            ) && !launch_uninstall(&command)
                            {
                                error();
                            }
                        }),
                    ));
                }
                let mut rows = vec![item_info(
                    app.name.clone(),
                    String::new(),
                    optional_size(app.size),
                    app.icon.clone(),
                )];
                if !actions.is_empty() {
                    rows.push(item_buttons(actions));
                }
                page.groups.push(g0(rows));
            }
            if page.groups.len() == 1 {
                page.groups.push(status("Nenhum aplicativo encontrado."));
            }
            page
        }),
    );
}

fn choose_folder() -> Option<PathBuf> {
    unsafe {
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        dialog
            .SetOptions(
                dialog.GetOptions().ok()?
                    | FOS_PICKFOLDERS
                    | FOS_FORCEFILESYSTEM
                    | FOS_PATHMUSTEXIST,
            )
            .ok()?;
        dialog.Show(window()).ok()?;
        let path = dialog
            .GetResult()
            .ok()?
            .GetDisplayName(SIGDN_FILESYSPATH)
            .ok()?;
        use std::os::windows::ffi::OsStringExt;
        let result = PathBuf::from(std::ffi::OsString::from_wide(path.as_wide()));
        CoTaskMemFree(Some(path.0 as *const c_void));
        Some(result)
    }
}

#[derive(Default)]
struct CustomScan {
    path: Option<PathBuf>,
    result: Option<(Vec<ScannedFile>, bool)>,
    pending: bool,
}

thread_local! {
    static CUSTOM: RefCell<HashMap<String, CustomScan>> = RefCell::default();
}

fn choose_large(root: &str) {
    if crate::modo_foto() {
        return;
    }
    if CUSTOM.with_borrow(|state| state.get(root).is_some_and(|entry| entry.pending)) {
        return;
    }
    let Some(path) = choose_folder() else { return };
    if !scan::on_drive(&path, root) {
        unsafe {
            MessageBoxW(
                window(),
                pc(&wz(&tr("Escolha uma pasta na unidade selecionada."))),
                pc(&wz(&tr(LARGE))),
                MB_OK | MB_ICONINFORMATION,
            );
        }
        return;
    }
    CUSTOM.with_borrow_mut(|state| {
        state.insert(
            root.into(),
            CustomScan {
                path: Some(path.clone()),
                result: None,
                pending: true,
            },
        );
    });
    refresh();
    let root = root.to_owned();
    std::thread::spawn(move || {
        let result = scan::scan_large(&path);
        na_interface(Box::new(move || {
            CUSTOM.with_borrow_mut(|state| {
                if let Some(entry) = state
                    .get_mut(&root)
                    .filter(|entry| entry.path.as_ref() == Some(&path))
                {
                    entry.result = Some(result);
                    entry.pending = false;
                }
            });
            refresh();
        }));
    });
}

fn open_large(root: &str) {
    let root = root.to_owned();
    push(LARGE, Rc::new(move || large_files(&root)));
}

fn large_files(root: &str) -> Page {
    let mut page = Page::default();
    let drive = root.to_owned();
    let busy = STATE.with_borrow(|state| state.busy.is_some());
    page.groups.push(plain(buttons(vec![(
        "Analisar Outra Pasta…",
        f0(move || choose_large(&drive)),
    )])));
    let custom = CUSTOM.with_borrow(|state| {
        state
            .get(root)
            .map(|scan| (scan.pending, scan.result.clone(), scan.path.clone()))
    });
    let data = current(root);
    let (files, partial) = match custom {
        Some((true, _, _)) => {
            page.groups.push(status(WAIT));
            return page;
        }
        Some((false, Some(result), Some(path))) => {
            let path = path.to_string_lossy().into_owned();
            page.groups.push(plain(custom_path(path)));
            result
        }
        _ => match &data {
            Some(data) => (data.large.clone(), data.large_partial),
            None => {
                page.groups.push(status(WAIT));
                return page;
            }
        },
    };
    page.groups
        .push(status("Mostrando até 100 arquivos a partir de 50 MB."));
    if busy {
        page.groups.push(status("Limpando o armazenamento…"));
    }
    if partial {
        page.groups.push(status(
            "A análise com tempo limitado retornou resultados parciais.",
        ));
    }
    if files.is_empty() {
        page.groups
            .push(status("Nenhum arquivo grande encontrado."));
    }
    for file in files {
        let path = file.path.clone();
        let reveal_path = path.clone();
        let drive = root.to_owned();
        let mut actions = vec![(
            "Mostrar no Finder",
            f0(move || {
                if !crate::modo_foto() && !reveal(&reveal_path) {
                    error();
                }
            }),
        )];
        if !busy {
            let file_to_trash = file.clone();
            actions.push((
                "Mover para a Lixeira",
                f0(move || {
                    if confirm("Mover para a Lixeira", "Mover este arquivo para a Lixeira?") {
                        let file = file_to_trash.clone();
                        run_cleanup(drive.clone(), move || {
                            if !file.unchanged() {
                                return (false, vec![]);
                            }
                            let ok = trash_files(std::slice::from_ref(&file.path));
                            (ok, vec![file.path])
                        });
                    }
                }),
            ));
        }
        let name = file
            .path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let detail = file
            .path
            .parent()
            .unwrap_or(&file.path)
            .to_string_lossy()
            .into_owned();
        page.groups.push(g0(vec![
            item_info(name, detail, display_size(file.size), None),
            item_buttons(actions),
        ]));
    }
    page
}

fn custom_path(path: String) -> Row {
    custom(28.0, move |c, r| text_raw(c, &path, r, &c.note, c.text2))
}

fn cleanup_label(kind: CleanupKind) -> &'static str {
    match kind {
        CleanupKind::Bin => "Lixeira",
        CleanupKind::Temp => "Arquivos Temporários do Usuário",
        CleanupKind::Thumbnails => "Cache de Miniaturas",
        CleanupKind::DirectX => "Cache de Shaders do DirectX",
        CleanupKind::Downloads => "Downloads",
    }
}

fn open_cleanup(root: &str) {
    let root = root.to_owned();
    let excluded = Rc::new(RefCell::new(HashSet::from([CleanupKind::Downloads])));
    push(TEMP, Rc::new(move || cleanup_page(&root, &excluded)));
}

fn check_row(
    label: &'static str,
    size: String,
    checked: bool,
    enabled: bool,
    click: impl Fn() + 'static,
) -> Row {
    let mut row = custom(42.0, move |c, r| unsafe {
        let color = if enabled { c.text } else { c.text3 };
        let x = r.left + 12.0;
        let y = r.top + 12.0;
        let right = r.right - 12.0;
        let size_left = right - crate::text_width(&size, &c.note) - 3.0;
        fill_rr(
            c,
            rf(x, y, x + 17.0, y + 17.0),
            4.0,
            if checked { c.accent } else { c.line },
        );
        if checked {
            text_raw(
                c,
                "✓",
                rf(x, y - 1.0, x + 17.0, y + 18.0),
                &c.note_center,
                gg_rgb(0xFFFFFF),
            );
        } else {
            fill_rr(c, rf(x + 1.0, y + 1.0, x + 16.0, y + 16.0), 3.0, c.group);
        }
        crate::text(
            c,
            label,
            rf(x + 27.0, r.top, size_left - 8.0, r.bottom),
            &c.body,
            color,
        );
        text_raw(
            c,
            &size,
            rf(size_left, r.top, right, r.bottom),
            &c.note,
            c.text2,
        );
    });
    if enabled {
        row.click_at = Some(Rc::new(move |_, _| click()));
    }
    row
}

fn cleanup_page(root: &str, excluded: &Rc<RefCell<HashSet<CleanupKind>>>) -> Page {
    let mut page = Page::default();
    let busy = STATE.with_borrow(|state| state.busy.is_some());
    if busy {
        page.groups.push(status("Limpando o armazenamento…"));
        return page;
    }
    let Some(data) = current(root) else {
        page.groups.push(status(WAIT));
        return page;
    };
    let mut chosen = Vec::new();
    let mut rows = Vec::new();
    let mut total = 0;
    for item in &data.cleanup {
        let kind = item.kind;
        let excluded = excluded.clone();
        let available = item.size.is_some_and(|size| size > 0);
        let checked = available && !excluded.borrow().contains(&kind);
        if checked {
            chosen.push(kind);
            total += item.size.unwrap_or_default();
        }
        rows.push(check_row(
            cleanup_label(kind),
            optional_size(item.size),
            checked,
            available,
            move || {
                let mut set = excluded.borrow_mut();
                if !set.remove(&kind) {
                    set.insert(kind);
                }
                drop(set);
                refresh();
            },
        ));
    }
    rows.push(value_s("Tamanho Selecionado", &display_size(total)));
    page.groups.push(g0(rows));
    if !chosen.is_empty() {
        let drive = root.to_owned();
        page.groups.push(plain(buttons(vec![("Remover Arquivos", f0(move || {
            if confirm("Remover Arquivos", "Remover os arquivos selecionados? A Lixeira e os arquivos temporários são apagados permanentemente. Os arquivos de Downloads vão para a Lixeira.") {
                let jobs = data.clone();
                let chosen = chosen.clone();
                let root = drive.clone();
                run_cleanup(drive.clone(), move || cleanup_files(&root, &jobs, &chosen));
            }
        }))])));
    }
    page
}

fn open_recommendations(root: &str) {
    let root = root.to_owned();
    push(RECOMMENDATIONS, Rc::new(move || recommendations(&root)));
}

fn recommendations(root: &str) -> Page {
    let data = summary(root);
    let size = data.as_ref().and_then(|d| d.recycle_bin);
    let busy = STATE.with_borrow(|state| state.busy.is_some());
    let mut page = Page::default();
    let drive = root.to_owned();
    let mut bin = button(
        "Lixeira",
        "Esvaziar Agora",
        move || {
            if confirm(
                "Lixeira",
                "Esvaziar permanentemente a Lixeira desta unidade?",
            ) {
                let root = drive.clone();
                run_cleanup(drive.clone(), move || (empty_bin(&root), vec![]));
            }
        },
        "",
    );
    bin.detail = optional_size(size);
    bin.enabled = !busy && size.is_some_and(|bytes| bytes > 0);
    page.groups.push(g0(vec![bin]));
    page.groups.push(g0(vec![nav(
        "Limpar Arquivos Temporários",
        root,
        open_cleanup,
        0xE74D,
        String::new(),
    )]));
    page.groups.push(g0(vec![nav(
        "Revisar Arquivos Grandes",
        root,
        open_large,
        0xE8A5,
        String::new(),
    )]));
    page.groups.push(g0(vec![link(
        "Otimizar Unidades",
        || {
            if !crate::modo_foto() && !shell_open("dfrgui.exe", None) {
                open_uri("ms-settings:storagesense");
            }
        },
        0xEDA2,
        C_GRAY,
    )]));
    if busy || data.is_none() {
        page.groups.push(status(if busy {
            "Limpando o armazenamento…"
        } else {
            WAIT
        }));
    }
    page
}

fn empty_bin(root: &str) -> bool {
    unsafe {
        SHEmptyRecycleBinW(
            HWND::default(),
            pc(&wz(root)),
            SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI | SHERB_NOSOUND,
        )
    }
    .is_ok()
}

fn trash_files(paths: &[PathBuf]) -> bool {
    if paths.is_empty() {
        return true;
    }
    unsafe {
        let initialized = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
        if initialized.is_err() {
            return false;
        }
        let ok = (|| -> Result<bool> {
            let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_INPROC_SERVER)?;
            op.SetOperationFlags(
                FOF_ALLOWUNDO
                    | FOFX_RECYCLEONDELETE
                    | FOF_NO_CONNECTED_ELEMENTS
                    | FOF_WANTNUKEWARNING
                    | FOF_NOERRORUI
                    | FOF_SILENT
                    | FOFX_EARLYFAILURE,
            )?;
            let mut all = true;
            for path in paths {
                if !scan::safe_path(path) || !path.is_file() {
                    all = false;
                    continue;
                }
                let item: IShellItem = SHCreateItemFromParsingName(pc(&scan::wide(path)), None)?;
                op.DeleteItem(&item, None)?;
            }
            op.PerformOperations()?;
            Ok(
                all && !op.GetAnyOperationsAborted()?.as_bool()
                    && paths.iter().all(|p| !p.exists()),
            )
        })()
        .unwrap_or(false);
        CoUninitialize();
        ok
    }
}

fn cleanup_files(root: &str, jobs: &Scan, kinds: &[CleanupKind]) -> (bool, Vec<PathBuf>) {
    let mut ok = true;
    let mut removed = Vec::new();
    for item in jobs
        .cleanup
        .iter()
        .filter(|item| kinds.contains(&item.kind))
    {
        if item.kind == CleanupKind::Bin {
            ok &= empty_bin(root);
            continue;
        }
        let mut downloads = Vec::new();
        for file in &item.files {
            if !file.unchanged() {
                ok = false;
            } else if item.kind == CleanupKind::Downloads {
                downloads.push(file.path.clone());
            } else if std::fs::remove_file(&file.path).is_ok() {
                removed.push(file.path.clone());
            } else if !matches!(item.kind, CleanupKind::Temp | CleanupKind::Thumbnails | CleanupKind::DirectX) {
                // caches e temporários presos por outro programa (o Explorador segura o thumbcache) ficam para a
                // próxima vez, como na Limpeza de Disco do Windows; não é erro
                ok = false;
            }
        }
        ok &= trash_files(&downloads);
        removed.extend(downloads);
    }
    (ok, removed)
}

fn run_cleanup(root: String, operation: impl FnOnce() -> (bool, Vec<PathBuf>) + Send + 'static) {
    let snapshots = STATE.with_borrow_mut(|state| {
        if state.busy.is_some() {
            return None;
        }
        state.busy = Some(root.clone());
        state.pending.remove(&root);
        state.scans.remove(&root);
        state.summaries.remove(&root);
        Some(state.summaries.clone())
    });
    let Some(snapshots) = snapshots else { return };
    let invalidated = cache::publish(snapshots);
    refresh();
    std::thread::spawn(move || {
        let _ = invalidated.recv();
        let (ok, removed) = operation();
        let removed = removed
            .into_iter()
            .filter(|path| !path.exists())
            .collect::<HashSet<_>>();
        let data = Arc::new(scan::scan(&root, scan::applications()));
        let drives = Arc::new(sistema::disks());
        na_interface(Box::new(move || {
            let summaries = STATE.with_borrow_mut(|state| {
                state.busy = None;
                state.update_drives(drives);
                state.install(&root, data);
                state.summaries.clone()
            });
            drop(cache::publish(summaries));
            CUSTOM.with_borrow_mut(|state| {
                if let Some((files, _)) =
                    state.get_mut(&root).and_then(|entry| entry.result.as_mut())
                {
                    files.retain(|file| !removed.contains(&file.path));
                }
            });
            refresh();
            if !ok {
                error();
            }
        }));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn disk(serial: u32, free: u64) -> Arc<Vec<Disk>> {
        Arc::new(vec![Disk {
            root: String::from("D:\\"),
            label: String::new(),
            total: 100,
            free,
            serial: Some(serial),
        }])
    }

    #[test]
    fn reopening_preserves_details_and_replaced_drive_discards_pending_work() {
        let mut state = State::default();
        let root = "D:\\";
        state.update_drives(disk(10, 30));
        let scan = Arc::new(Scan {
            apps_size: 50,
            ..Scan::default()
        });
        state.install(root, scan.clone());
        state.pending.insert(root.into(), 42);
        state.update_drives(disk(10, 29));
        assert!(Arc::ptr_eq(&state.scans[root], &scan));
        assert_eq!(state.summaries[root].apps_size, 50);
        assert_eq!(state.pending[root], 42);
        state.update_drives(disk(11, 40));
        assert!(!state.scans.contains_key(root));
        assert!(!state.summaries.contains_key(root));
        assert!(!state.pending.contains_key(root));
    }
}
