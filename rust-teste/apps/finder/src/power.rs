//! Finder Power Tools:
//! - Safe 2-phase Bulk Rename (replace, prefix/suffix, padded numbering) with collision validation
//! - Command Palette overlay (`Ctrl+Shift+P`) & interactive Bulk Rename preview overlay
//! - Opt-in asynchronous background folder size calculation
//! - Opt-in asynchronous Git repository status badges

#![allow(dead_code)]

use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::fs;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use comum::campo::TextField;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Direct2D::Common::*;
use comum::windows::Win32::Graphics::Direct2D::*;
use comum::windows::Win32::UI::WindowsAndMessaging::PostMessageW;
use comum::windows::Win32::UI::WindowsAndMessaging::WM_APP;
use comum::*;

use crate::acoes::stem_of;
use crate::base::*;
use crate::desenho::*;
use crate::estado::*;
use crate::pasta::reload;
use crate::selected_paths;

pub const WM_APP_FOLDERSIZE: u32 = WM_APP + 35;
pub const WM_APP_GITSTATUS: u32 = WM_APP + 36;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
static WORKER_GEN: AtomicU64 = AtomicU64::new(1);

// ---- A. Bulk Rename Engine ----
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RenameRule {
    ReplaceText { find: String, replace: String, case_sensitive: bool },
    AddText { text: String, before_name: bool },
    Format { base_name: String, start_index: usize, pad_width: usize },
}

pub fn parse_bulk_command(spec: &str) -> Option<RenameRule> {
    let t = spec.trim();
    if t.is_empty() {
        return None;
    }
    let low = t.to_ascii_lowercase();
    if let Some(rest) = t.strip_prefix("s/") {
        if let Some((a, b)) = rest.split_once('/') {
            let b = b.strip_suffix('/').unwrap_or(b);
            if !a.is_empty() {
                return Some(RenameRule::ReplaceText { find: a.to_string(), replace: b.to_string(), case_sensitive: false });
            }
        }
    }
    if let Some((a, b)) = t.split_once("->") {
        let a = a.trim();
        let b = b.trim();
        if !a.is_empty() {
            return Some(RenameRule::ReplaceText { find: a.to_string(), replace: b.to_string(), case_sensitive: false });
        }
    }
    if low.starts_with("prefix:") {
        let txt = t["prefix:".len()..].to_string();
        if !txt.is_empty() {
            return Some(RenameRule::AddText { text: txt, before_name: true });
        }
    }
    if low.starts_with("suffix:") {
        let txt = t["suffix:".len()..].to_string();
        if !txt.is_empty() {
            return Some(RenameRule::AddText { text: txt, before_name: false });
        }
    }
    if low.starts_with("format:") {
        let body = t["format:".len()..].trim();
        if body.is_empty() {
            return None;
        }
        let mut parts = body.rsplitn(2, ' ');
        let last = parts.next().unwrap_or("");
        if let (Some(base), Ok(start)) = (parts.next(), last.parse::<usize>()) {
            let base_name = base.trim().to_string();
            if !base_name.is_empty() {
                return Some(RenameRule::Format { base_name, start_index: start, pad_width: 3 });
            }
        }
        return Some(RenameRule::Format { base_name: body.to_string(), start_index: 1, pad_width: 3 });
    }
    None
}

fn replace_case_insensitive(hay: &str, find: &str, repl: &str) -> String {
    if find.is_empty() {
        return hay.to_string();
    }
    let h_low = hay.to_lowercase();
    let f_low = find.to_lowercase();
    if h_low.len() != hay.len() || f_low.len() != find.len() {
        return hay.replace(find, repl);
    }
    let mut out = String::with_capacity(hay.len());
    let mut pos = 0;
    while let Some(idx) = h_low[pos..].find(&f_low) {
        out.push_str(&hay[pos..pos + idx]);
        out.push_str(repl);
        pos += idx + find.len();
    }
    out.push_str(&hay[pos..]);
    out
}

fn apply_rule_name(raw_name: &str, is_dir: bool, idx: usize, rule: &RenameRule) -> String {
    let (mut stem, mut ext) = stem_of(raw_name);
    if is_dir {
        stem = raw_name.to_string();
        ext.clear();
    }
    match rule {
        RenameRule::ReplaceText { find, replace, case_sensitive } => {
            if *case_sensitive {
                raw_name.replace(find, replace)
            } else {
                replace_case_insensitive(raw_name, find, replace)
            }
        }
        RenameRule::AddText { text, before_name } => {
            if *before_name {
                format!("{text}{raw_name}")
            } else {
                format!("{stem}{text}{ext}")
            }
        }
        RenameRule::Format { base_name, start_index, pad_width } => {
            let n = start_index + idx;
            format!("{base_name} {:0w$}{ext}", n, w = *pad_width)
        }
    }
}

fn invalid_win_filename(name: &str) -> bool {
    name.is_empty() || name == "." || name == ".." || name.chars().any(|c| matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
}

/// Validates and computes `(old_path, new_path)` pairs for bulk rename.
pub fn plan_bulk_rename(paths: &[String], rule: &RenameRule) -> Result<Vec<(String, String)>, String> {
    let mut plan = Vec::with_capacity(paths.len());
    let src_set: HashSet<String> = paths.iter().map(|p| p.to_lowercase()).collect();
    let mut seen_dst: HashSet<String> = HashSet::new();

    for (idx, raw) in paths.iter().enumerate() {
        let p = Path::new(raw);
        let name = file_name(raw);
        let is_d = fs::symlink_metadata(p).map(|m| m.is_dir()).unwrap_or(false);
        let next_name = apply_rule_name(&name, is_d, idx, rule).trim().to_string();
        if invalid_win_filename(&next_name) {
            return Err(format!("{} '{next_name}'", tr_pick("Nome inválido:", "Invalid target name:")));
        }
        let next_path = join(&parent(raw), &next_name);
        let key = next_path.to_lowercase();
        if !seen_dst.insert(key.clone()) {
            return Err(format!("{} '{next_name}'", tr_pick("Nome repetido:", "Duplicate target name:")));
        }
        if !same_path(raw, &next_path) && !src_set.contains(&key) && fs::symlink_metadata(&next_path).is_ok() {
            return Err(format!("{} '{next_name}'", tr_pick("Já existe no disco:", "Already exists on disk:")));
        }
        plan.push((raw.clone(), next_path));
    }
    Ok(plan)
}

/// Executes a two-phase rename so cyclic swaps (`a.txt` <-> `b.txt`) and case-only changes never collide.
pub fn execute_bulk_rename(plan: &[(String, String)]) -> Result<usize, String> {
    let changed: Vec<(String, String)> = plan.iter().filter(|(a, b)| a != b).cloned().collect();
    if changed.is_empty() {
        return Ok(0);
    }
    let stamp = std::process::id();
    let mut temps: Vec<(String, String, String)> = Vec::with_capacity(changed.len());
    for (idx, (src, dst)) in changed.iter().enumerate() {
        let tmp = join(&parent(src), &format!(".wacos-ren-{stamp}-{idx}.tmp"));
        if let Err(e) = fs::rename(src, &tmp) {
            for (_, old, t) in temps.into_iter().rev() {
                let _ = fs::rename(&t, &old);
            }
            return Err(e.to_string());
        }
        temps.push((dst.clone(), src.clone(), tmp));
    }
    for (i, (dst, _, tmp)) in temps.iter().enumerate() {
        if let Err(e) = fs::rename(tmp, dst) {
            for j in (0..i).rev() {
                let _ = fs::rename(&temps[j].0, &temps[j].2);
            }
            for (_, old, t) in temps.into_iter().rev() {
                let _ = fs::rename(&t, &old);
            }
            return Err(e.to_string());
        }
    }
    Ok(temps.len())
}

// ---- B. Command Palette ----
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PaletteCmd {
    BulkRename,
    NewFolder,
    NewTab,
    CloseTab,
    CopyPath,
    ToggleHidden,
    TogglePathBar,
    ToggleFolderSizes,
    ToggleGitBadges,
    ViewIcons,
    ViewList,
    ViewColumns,
    ViewGallery,
    SortName,
    SortDate,
    SortSize,
    SortKind,
    QuickLook,
    Compress,
    FinderSettings,
}

/// comando, nome em português, nome em inglês e palavras extras para a busca
pub const ALL_CMDS: &[(PaletteCmd, &str, &str, &str)] = &[
    (PaletteCmd::BulkRename, "Renomear Itens Selecionados em Lote…", "Bulk Rename Selected Items…", "rename batch prefix suffix replace"),
    (PaletteCmd::NewFolder, "Nova Pasta", "New Folder", "mkdir create ctrl+shift+n"),
    (PaletteCmd::NewTab, "Nova Aba", "New Tab", "ctrl+t"),
    (PaletteCmd::CloseTab, "Fechar Aba", "Close Tab", "ctrl+w"),
    (PaletteCmd::CopyPath, "Copiar Caminho Completo", "Copy Full Path", "ctrl+alt+c pathname"),
    (PaletteCmd::ToggleHidden, "Mostrar ou Ocultar Arquivos Ocultos", "Toggle Hidden Files", "ctrl+shift+. dotfiles"),
    (PaletteCmd::TogglePathBar, "Mostrar ou Ocultar Barra de Caminho", "Toggle Path Bar", "ctrl+alt+p breadcrumb"),
    (PaletteCmd::ToggleFolderSizes, "Ativar ou Desativar Tamanhos de Pastas", "Toggle Background Folder Sizes", "size dir measure"),
    (PaletteCmd::ToggleGitBadges, "Mostrar ou Ocultar Estado do Git", "Toggle Git Status Badges", "git repo modified"),
    (PaletteCmd::ViewIcons, "Ver como Ícones", "View as Icons", "ctrl+1 grid"),
    (PaletteCmd::ViewList, "Ver como Lista", "View as List", "ctrl+2 details"),
    (PaletteCmd::ViewColumns, "Ver como Colunas", "View as Columns", "ctrl+3 miller"),
    (PaletteCmd::ViewGallery, "Ver como Galeria", "View as Gallery", "ctrl+4 coverflow"),
    (PaletteCmd::SortName, "Ordenar por Nome", "Sort by Name", "order"),
    (PaletteCmd::SortDate, "Ordenar por Data de Modificação", "Sort by Date Modified", "order"),
    (PaletteCmd::SortSize, "Ordenar por Tamanho", "Sort by Size", "order"),
    (PaletteCmd::SortKind, "Ordenar por Tipo", "Sort by Kind", "order type"),
    (PaletteCmd::QuickLook, "Visualização Rápida", "Quick Look Preview", "space"),
    (PaletteCmd::Compress, "Comprimir Seleção em ZIP", "Compress Selected to ZIP", "archive zip"),
    (PaletteCmd::FinderSettings, "Ajustes do Finder…", "Finder Settings…", "ctrl+, preferences"),
];

pub fn filter_commands(q: &str) -> Vec<usize> {
    let ql = q.trim().to_lowercase();
    if ql.is_empty() {
        return (0..ALL_CMDS.len()).collect();
    }
    let toks: Vec<&str> = ql.split_whitespace().collect();
    let mut scored: Vec<(i32, usize)> = Vec::new();
    for (i, (_, pt, en, keys)) in ALL_CMDS.iter().enumerate() {
        let ll = tr_pick(pt, en).to_lowercase();
        // o nome em inglês continua valendo na busca em qualquer idioma
        let kl = format!("{} {keys}", en.to_lowercase());
        if !toks.iter().all(|t| ll.contains(t) || kl.contains(t)) {
            continue;
        }
        let s = if ll.starts_with(&ql) { 30 } else if toks.iter().all(|t| ll.contains(t)) { 20 } else { 10 };
        scored.push((s, i));
    }
    scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    scored.into_iter().map(|(_, i)| i).collect()
}

// ---- C. Background Folder Sizes ----
pub fn folder_size_bounded(dir: &Path, cur_gen: u64) -> Option<u64> {
    const MAX_ENTRIES: usize = 50_000;
    const MAX_DEPTH: usize = 16;
    let mut total = 0u64;
    let mut seen = 0usize;
    let mut stack = vec![(dir.to_path_buf(), 0usize)];
    while let Some((p, depth)) = stack.pop() {
        if WORKER_GEN.load(Ordering::Relaxed) != cur_gen {
            return None;
        }
        let Ok(rd) = fs::read_dir(&p) else { continue };
        for ent in rd.flatten() {
            seen += 1;
            if seen > MAX_ENTRIES {
                return Some(total);
            }
            let Ok(md) = fs::symlink_metadata(ent.path()) else { continue };
            if md.file_type().is_symlink() {
                continue;
            }
            if md.is_dir() {
                if depth < MAX_DEPTH {
                    stack.push((ent.path(), depth + 1));
                }
            } else {
                total = total.saturating_add(md.len());
            }
        }
    }
    Some(total)
}

pub fn request_folder_sizes(hwnd: HWND, dirs: Vec<String>, gen: u64) {
    if dirs.is_empty() || hwnd.0.is_null() {
        return;
    }
    let hw = hwnd.0 as isize;
    std::thread::spawn(move || {
        let mut results = Vec::new();
        for d in dirs {
            if WORKER_GEN.load(Ordering::Relaxed) != gen {
                return;
            }
            if let Some(sz) = folder_size_bounded(Path::new(&d), gen) {
                results.push((d, sz));
            }
        }
        if WORKER_GEN.load(Ordering::Relaxed) != gen || results.is_empty() {
            return;
        }
        let boxed = Box::into_raw(Box::new((gen, results)));
        unsafe {
            if PostMessageW(HWND(hw as *mut c_void), WM_APP_FOLDERSIZE, WPARAM(0), LPARAM(boxed as isize)).is_err() {
                drop(Box::from_raw(boxed));
            }
        }
    });
}

// ---- D. Git Status Badges ----
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum GitBadge {
    Modified,
    Added,
    Untracked,
    Renamed,
    Conflict,
}

impl GitBadge {
    pub fn symbol(self) -> &'static str {
        match self {
            GitBadge::Modified => "M",
            GitBadge::Added => "A",
            GitBadge::Untracked => "?",
            GitBadge::Renamed => "R",
            GitBadge::Conflict => "!",
        }
    }
    pub fn color(self) -> D2D1_COLOR_F {
        match self {
            GitBadge::Modified => rgb(235, 165, 35, 1.0),
            GitBadge::Added => rgb(52, 199, 89, 1.0),
            GitBadge::Untracked => rgb(10, 132, 255, 1.0),
            GitBadge::Renamed => rgb(175, 82, 222, 1.0),
            GitBadge::Conflict => rgb(255, 69, 58, 1.0),
        }
    }
    fn rank(self) -> u8 {
        match self {
            GitBadge::Conflict => 5,
            GitBadge::Modified => 4,
            GitBadge::Renamed => 3,
            GitBadge::Added => 2,
            GitBadge::Untracked => 1,
        }
    }
}

pub fn find_git_root(dir: &Path) -> Option<PathBuf> {
    let mut cur = Some(dir);
    while let Some(d) = cur {
        if d.join(".git").exists() {
            return Some(d.to_path_buf());
        }
        cur = d.parent();
    }
    None
}

pub fn parse_git_porcelain_z(repo_root: &Path, raw: &[u8]) -> HashMap<String, GitBadge> {
    let mut map: HashMap<String, GitBadge> = HashMap::new();
    let mut parts = raw.split(|&b| b == 0).peekable();
    let root_norm = repo_root.to_string_lossy().trim_end_matches('\\').to_string();
    while let Some(rec) = parts.next() {
        if rec.len() < 4 {
            continue;
        }
        let x = rec[0] as char;
        let y = rec[1] as char;
        let rel = String::from_utf8_lossy(&rec[3..]).replace('/', "\\");
        let badge = match (x, y) {
            ('U', _) | (_, 'U') | ('A', 'A') | ('D', 'D') => GitBadge::Conflict,
            ('?', '?') => GitBadge::Untracked,
            ('R', _) | ('C', _) => {
                // porcelain -z puts the original path as the next NUL token
                let _ = parts.next();
                GitBadge::Renamed
            }
            ('A', _) => GitBadge::Added,
            _ => GitBadge::Modified,
        };
        let full = join(&root_norm, rel.trim_start_matches('\\'));
        let key = full.to_lowercase();
        map.entry(key).and_modify(|cur| {
            if badge.rank() > cur.rank() {
                *cur = badge;
            }
        }).or_insert(badge);

        // Propagate status to ancestor directories inside repo_root
        let mut p = Path::new(&full).parent();
        while let Some(par) = p {
            let ps = par.to_string_lossy().to_lowercase();
            if ps.len() < root_norm.len() {
                break;
            }
            map.entry(ps).and_modify(|cur| {
                if badge.rank() > cur.rank() {
                    *cur = badge;
                }
            }).or_insert(badge);
            if same_path(&par.to_string_lossy(), &root_norm) {
                break;
            }
            p = par.parent();
        }
    }
    map
}

/// o git.exe das instalações conhecidas antes do PATH (uma pasta qualquer no PATH, ou a própria pasta aberta, não
/// troca o git por outro programa)
fn git_exe() -> &'static std::path::PathBuf {
    static GIT: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
    GIT.get_or_init(|| {
        let mut bases: Vec<std::path::PathBuf> = Vec::new();
        for var in ["ProgramW6432", "ProgramFiles", "ProgramFiles(x86)"] {
            if let Ok(v) = std::env::var(var) {
                bases.push(Path::new(&v).join("Git"));
            }
        }
        if let Ok(v) = std::env::var("LOCALAPPDATA") {
            bases.push(Path::new(&v).join("Programs").join("Git"));
        }
        for b in bases {
            for sub in ["cmd", "bin"] {
                let exe = b.join(sub).join("git.exe");
                if exe.is_file() {
                    return exe;
                }
            }
        }
        std::path::PathBuf::from("git")
    })
}

pub fn request_git_badges(hwnd: HWND, folder: String, gen: u64) {
    if folder.is_empty() || hwnd.0.is_null() {
        return;
    }
    let hw = hwnd.0 as isize;
    std::thread::spawn(move || {
        let Some(root) = find_git_root(Path::new(&folder)) else { return };
        // core.fsmonitor de um repositório baixado roda um programa qualquer a cada status: desligado. Sem travas
        // opcionais, o status em segundo plano não disputa o index.lock com o git da pessoa
        let out = Command::new(git_exe())
            .args(["--no-optional-locks", "-c", "core.fsmonitor=false", "-C", &root.to_string_lossy(), "status", "--porcelain=v1", "-z", "--untracked-files=normal"])
            .creation_flags(CREATE_NO_WINDOW)
            .output();
        let Ok(out) = out else { return };
        if !out.status.success() || WORKER_GEN.load(Ordering::Relaxed) != gen {
            return;
        }
        let map = parse_git_porcelain_z(&root, &out.stdout);
        let boxed = Box::into_raw(Box::new((gen, map)));
        unsafe {
            if PostMessageW(HWND(hw as *mut c_void), WM_APP_GITSTATUS, WPARAM(0), LPARAM(boxed as isize)).is_err() {
                drop(Box::from_raw(boxed));
            }
        }
    });
}

// ---- Finder Integration & Overlays ----
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum OverlayMode {
    #[default]
    None,
    Palette,
    BulkRename,
}

pub fn on_folder_loaded() {
    let gen = WORKER_GEN.fetch_add(1, Ordering::Relaxed) + 1;
    let st = s();
    st.folder_sizes.clear();
    st.git_map.clear();
    if st.folder.is_empty() || st.tag_view >= 0 {
        return;
    }
    if st.calc_folder_sizes {
        let dirs: Vec<String> = st.items.iter().filter(|e| e.dir).map(|e| e.path.clone()).collect();
        request_folder_sizes(st.hwnd, dirs, gen);
    }
    if st.git_badges {
        request_git_badges(st.hwnd, st.folder.clone(), gen);
    }
}

pub unsafe fn on_foldersize_msg(l: LPARAM) {
    if l.0 == 0 {
        return;
    }
    let (gen, items) = *Box::from_raw(l.0 as *mut (u64, Vec<(String, u64)>));
    if gen != WORKER_GEN.load(Ordering::Relaxed) {
        return;
    }
    for (p, sz) in items {
        s().folder_sizes.insert(p.to_lowercase(), sz);
    }
    crate::invalidate();
}

pub unsafe fn on_gitstatus_msg(l: LPARAM) {
    if l.0 == 0 {
        return;
    }
    let (gen, map) = *Box::from_raw(l.0 as *mut (u64, HashMap<String, GitBadge>));
    if gen != WORKER_GEN.load(Ordering::Relaxed) {
        return;
    }
    s().git_map = map;
    crate::invalidate();
}

pub fn palette_open(on: bool) {
    let st = s();
    st.power_mode = if on { OverlayMode::Palette } else { OverlayMode::None };
    st.power_field = TextField::default();
    st.power_sel = 0;
    st.power_err.clear();
    if on {
        st.view_opts = false;
        st.go_open = false;
        st.search_focus = false;
    }
    crate::invalidate();
}

pub fn bulk_rename_open() {
    if s().tag_view == VIEW_TRASH {
        return; // os arquivos internos da Lixeira não mudam de nome (ver start_rename)
    }
    let paths = selected_paths();
    if paths.len() < 2 {
        flash(&tr("Selecione 2 ou mais itens para renomear em lote"));
        return;
    }
    let st = s();
    st.power_mode = OverlayMode::BulkRename;
    st.power_field = TextField::default();
    st.power_field.set_text("prefix:", false);
    st.power_field.select(7, 7);
    st.power_err.clear();
    st.view_opts = false;
    st.go_open = false;
    st.search_focus = false;
    crate::invalidate();
}

fn run_palette_cmd(cmd: PaletteCmd) {
    palette_open(false);
    match cmd {
        PaletteCmd::BulkRename => bulk_rename_open(),
        PaletteCmd::NewFolder => crate::vistas::new_folder(),
        PaletteCmd::NewTab => crate::painel::new_tab(&s().folder.clone()),
        PaletteCmd::CloseTab => crate::painel::close_tab(s().cur_tab),
        PaletteCmd::CopyPath => {
            let mut p = selected_paths();
            if p.is_empty() && !s().folder.is_empty() {
                p.push(s().folder.clone());
            }
            crate::copy_pathnames(&p);
        }
        PaletteCmd::ToggleHidden => crate::toggle_show_hidden(true),
        PaletteCmd::TogglePathBar => {
            s().path_bar = !s().path_bar;
            crate::rodape::sync_footer_h();
            crate::opcoes::save_options();
            crate::invalidate();
        }
        PaletteCmd::ToggleFolderSizes => {
            s().calc_folder_sizes = !s().calc_folder_sizes;
            crate::opcoes::save_options();
            on_folder_loaded();
            crate::invalidate();
        }
        PaletteCmd::ToggleGitBadges => {
            s().git_badges = !s().git_badges;
            crate::opcoes::save_options();
            on_folder_loaded();
            crate::invalidate();
        }
        PaletteCmd::ViewIcons => crate::opcoes::set_view(View::Icons),
        PaletteCmd::ViewList => crate::opcoes::set_view(View::List),
        PaletteCmd::ViewColumns => crate::opcoes::set_view(View::Columns),
        PaletteCmd::ViewGallery => crate::opcoes::set_view(View::Gallery),
        PaletteCmd::SortName => { s().sort_col = SortCol::Name; s().sort_asc = true; crate::opcoes::resort(); }
        PaletteCmd::SortDate => { s().sort_col = SortCol::Date; s().sort_asc = false; crate::opcoes::resort(); }
        PaletteCmd::SortSize => { s().sort_col = SortCol::Size; s().sort_asc = false; crate::opcoes::resort(); }
        PaletteCmd::SortKind => { s().sort_col = SortCol::Kind; s().sort_asc = true; crate::opcoes::resort(); }
        PaletteCmd::QuickLook => crate::quicklook::ql_toggle(),
        PaletteCmd::Compress => crate::acoes::compress_selected(),
        PaletteCmd::FinderSettings => crate::lateral::finder_settings(),
    }
}

fn accept_overlay() {
    match s().power_mode {
        OverlayMode::None => {}
        OverlayMode::Palette => {
            let hits = filter_commands(&s().power_field.string());
            if let Some(&idx) = hits.get(s().power_sel.max(0) as usize) {
                run_palette_cmd(ALL_CMDS[idx].0);
            }
        }
        OverlayMode::BulkRename => {
            let spec = s().power_field.string();
            let Some(rule) = parse_bulk_command(&spec) else {
                s().power_err = tr_pick("Use s/antigo/novo, buscar -> trocar, prefix:texto, suffix:texto ou format:Nome 1", "Use s/old/new, find -> replace, prefix:text, suffix:text, or format:Name 1");
                crate::invalidate();
                return;
            };
            let paths = selected_paths();
            let plan = match plan_bulk_rename(&paths, &rule) {
                Ok(p) => p,
                Err(e) => {
                    s().power_err = e;
                    crate::invalidate();
                    return;
                }
            };
            match execute_bulk_rename(&plan) {
                Ok(n) => {
                    palette_open(false);
                    flash(&tr_pick("{n} item(ns) renomeado(s)", "{n} item(s) renamed").replace("{n}", &n.to_string()));
                    reload();
                }
                Err(e) => {
                    s().power_err = e;
                    crate::invalidate();
                }
            }
        }
    }
}

pub fn overlay_key(vk: u16, shift: bool, ctrl: bool) -> bool {
    if s().power_mode == OverlayMode::None {
        return false;
    }
    match vk {
        0x1B => palette_open(false),
        0x0D => accept_overlay(),
        0x28 => {
            let max = filter_commands(&s().power_field.string()).len().saturating_sub(1) as i32;
            s().power_sel = (s().power_sel + 1).min(max);
            crate::invalidate();
        }
        0x26 => {
            s().power_sel = (s().power_sel - 1).max(0);
            crate::invalidate();
        }
        _ => {
            if s().power_field.on_key(vk, shift, ctrl) {
                s().power_sel = 0;
                s().power_err.clear();
                crate::invalidate();
            }
        }
    }
    true
}

pub fn overlay_char(c: u16) -> bool {
    if s().power_mode == OverlayMode::None {
        return false;
    }
    s().power_field.on_char(c);
    s().power_sel = 0;
    s().power_err.clear();
    crate::invalidate();
    true
}

fn overlay_rect() -> RectF {
    let (w_, _) = client_dip();
    let gw = 480f32.min(w_ - 20.0);
    let x = (w_ - gw) / 2.0;
    rf(x, 12.0, x + gw, 12.0 + 240.0)
}

pub fn overlay_click(p: Ponto) -> bool {
    if s().power_mode == OverlayMode::None {
        return false;
    }
    let r = overlay_rect();
    if !inr(&r, p) {
        palette_open(false);
        return true;
    }
    if s().power_mode == OverlayMode::Palette {
        let hits = filter_commands(&s().power_field.string());
        let y0 = r.top + 44.0;
        let i = ((p.y - y0) / 24.0).floor() as i32;
        if p.y >= y0 && i >= 0 && (i as usize) < hits.len().min(7) {
            run_palette_cmd(ALL_CMDS[hits[i as usize]].0);
        }
    }
    true
}

pub unsafe fn draw_overlay(rt: &ID2D1RenderTarget, pal: &Palette, b: &ID2D1SolidColorBrush) {
    if s().power_mode == OverlayMode::None {
        return;
    }
    let r = overlay_rect();
    let dark = s().dark;
    for k in (1..=4).rev() {
        let k = k as f32;
        fill_rr(rt, b, rf(r.left - k * 1.5, r.top - k + 4.0, r.right + k * 1.5, r.bottom + k * 2.0), 14.0 + k, col(0.0, 0.0, 0.0, if dark { 0.12 } else { 0.06 }));
    }
    fill_rr(rt, b, r, 14.0, if dark { col(0.16, 0.16, 0.18, 0.98) } else { col(0.98, 0.98, 0.99, 0.98) });
    stroke_rr(rt, b, inflate(r, -0.5), 13.5, if dark { col(1.0, 1.0, 1.0, 0.16) } else { col(0.0, 0.0, 0.0, 0.12) }, 1.0);
    let bb = br(b);
    let fr = rf(r.left + 14.0, r.top + 4.0, r.right - 14.0, r.top + 36.0);
    let tff = s().f.go_field.clone();
    if s().power_field.is_empty() {
        b.SetColor(&pal.text2);
        let hint = if s().power_mode == OverlayMode::Palette { tr_pick("Digite um comando…", "Type a command…") } else { tr_pick("prefix: / suffix: / s/antigo/novo / format:Base 1", "prefix: / suffix: / s/old/new / format:Base 1") };
        text(rt, &hint, &tff, fr, &bb);
    }
    if let (Ok(sel), Ok(txt)) = (rt.CreateSolidColorBrush(&col(pal.accent.r, pal.accent.g, pal.accent.b, 0.30), None), rt.CreateSolidColorBrush(&pal.text, None)) {
        let (sb, tb): (ID2D1Brush, ID2D1Brush) = (br(&sel), br(&txt));
        let caret = s().caret_on;
        s().power_field.draw(rt, app2d::dw(), &tff, fr, &tb, &sb, &tb, caret, false);
    }
    b.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.10) } else { col(0.0, 0.0, 0.0, 0.10) });
    rt.FillRectangle(&rf(r.left, r.top + 38.0, r.right, r.top + 39.0), b);
    let tfr = s().f.go_row.clone();
    if s().power_mode == OverlayMode::Palette {
        let hits = filter_commands(&s().power_field.string());
        for (i, &ci) in hits.iter().take(7).enumerate() {
            let y = r.top + 44.0 + i as f32 * 24.0;
            let on = i as i32 == s().power_sel;
            if on {
                fill_rr(rt, b, rf(r.left + 8.0, y, r.right - 8.0, y + 22.0), 8.0, pal.accent);
            }
            b.SetColor(&if on { col(1.0, 1.0, 1.0, 1.0) } else { pal.text });
            text(rt, &tr_pick(ALL_CMDS[ci].1, ALL_CMDS[ci].2), &tfr, rf(r.left + 16.0, y, r.right - 16.0, y + 22.0), &bb);
        }
    } else {
        let paths = selected_paths();
        let spec = s().power_field.string();
        if !s().power_err.is_empty() {
            b.SetColor(&rgb(255, 69, 58, 1.0));
            text(rt, &s().power_err.clone(), &tfr, rf(r.left + 16.0, r.top + 44.0, r.right - 16.0, r.top + 68.0), &bb);
        } else if let Some(rule) = parse_bulk_command(&spec) {
            match plan_bulk_rename(&paths, &rule) {
                Ok(plan) => {
                    for (i, (old_p, new_p)) in plan.iter().take(7).enumerate() {
                        let y = r.top + 44.0 + i as f32 * 24.0;
                        b.SetColor(&pal.text);
                        text(rt, &format!("{} → {}", file_name(old_p), file_name(new_p)), &tfr, rf(r.left + 16.0, y, r.right - 16.0, y + 22.0), &bb);
                    }
                }
                Err(e) => {
                    b.SetColor(&rgb(255, 69, 58, 1.0));
                    text(rt, &e, &tfr, rf(r.left + 16.0, r.top + 44.0, r.right - 16.0, r.top + 68.0), &bb);
                }
            }
        } else {
            b.SetColor(&pal.text2);
            text(rt, &tr_pick("Exemplos: prefix:2026_ | suffix:_v2 | s/foo/bar | format:Foto 1", "Examples: prefix:2026_ | suffix:_v2 | s/foo/bar | format:Shot 1"), &tfr, rf(r.left + 16.0, r.top + 44.0, r.right - 16.0, r.top + 68.0), &bb);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_dir(tag: &str) -> PathBuf {
        static SEQ: AtomicU64 = AtomicU64::new(1);
        let mut p = std::env::temp_dir();
        p.push(format!("wacos-power-{tag}-{}-{}", std::process::id(), SEQ.fetch_add(1, Ordering::Relaxed)));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn bulk_rename_plans_replace_prefix_suffix_and_format() {
        let root = tmp_dir("plan");
        let a = root.join("old report.pdf");
        let b = root.join("old photo.jpg");
        fs::write(&a, b"1").unwrap();
        fs::write(&b, b"2").unwrap();
        let paths = vec![a.to_string_lossy().into_owned(), b.to_string_lossy().into_owned()];

        let r1 = parse_bulk_command("s/old/new").unwrap();
        let p1 = plan_bulk_rename(&paths, &r1).unwrap();
        assert_eq!(file_name(&p1[0].1), "new report.pdf");

        let r2 = parse_bulk_command("suffix:_final").unwrap();
        let p2 = plan_bulk_rename(&paths, &r2).unwrap();
        assert_eq!(file_name(&p2[0].1), "old report_final.pdf");

        let r3 = parse_bulk_command("format:Item 5").unwrap();
        let p3 = plan_bulk_rename(&paths, &r3).unwrap();
        assert_eq!(file_name(&p3[0].1), "Item 005.pdf");
        assert_eq!(file_name(&p3[1].1), "Item 006.jpg");

        let bad = parse_bulk_command("prefix:bad/name").unwrap();
        assert!(plan_bulk_rename(&paths, &bad).is_err());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn cyclic_bulk_rename_swaps_safely() {
        let root = tmp_dir("swap");
        let a = root.join("alpha.txt");
        let b = root.join("beta.txt");
        fs::write(&a, b"A").unwrap();
        fs::write(&b, b"B").unwrap();
        let plan = vec![(a.to_string_lossy().into_owned(), b.to_string_lossy().into_owned()), (b.to_string_lossy().into_owned(), a.to_string_lossy().into_owned())];
        assert_eq!(execute_bulk_rename(&plan).unwrap(), 2);
        assert_eq!(fs::read(&a).unwrap(), b"B");
        assert_eq!(fs::read(&b).unwrap(), b"A");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn command_palette_and_git_porcelain_and_folder_size() {
        let cmds = filter_commands("hidden");
        assert_eq!(ALL_CMDS[cmds[0]].0, PaletteCmd::ToggleHidden);

        let root = tmp_dir("git");
        let sub = root.join("src");
        fs::create_dir_all(&sub).unwrap();
        fs::write(sub.join("a.rs"), b"123456").unwrap();
        let raw = b" M src/a.rs\0?? notes.txt\0R  new.rs\0old.rs\0";
        let g = parse_git_porcelain_z(&root, raw);
        assert_eq!(g.get(&sub.join("a.rs").to_string_lossy().to_lowercase()), Some(&GitBadge::Modified));
        assert_eq!(g.get(&sub.to_string_lossy().to_lowercase()), Some(&GitBadge::Modified));
        assert_eq!(g.get(&root.join("notes.txt").to_string_lossy().to_lowercase()), Some(&GitBadge::Untracked));
        assert_eq!(g.get(&root.join("new.rs").to_string_lossy().to_lowercase()), Some(&GitBadge::Renamed));

        let cur = WORKER_GEN.load(Ordering::Relaxed);
        assert_eq!(folder_size_bounded(&root, cur), Some(6));
        let _ = fs::remove_dir_all(&root);
    }
}
