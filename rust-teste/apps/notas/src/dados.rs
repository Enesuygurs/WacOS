//! Notas: o modelo (pastas, notas, parágrafos), a gravação em %APPDATA%\Shell\Notas (um .nota por nota e pastas.txt)
//! e as Notas Matemáticas (porte de src\notas\notas.h e dados.cpp).

use std::collections::HashMap;

use comum::*;

pub const S_TITLE: u8 = 0;
pub const S_HEADING: u8 = 1;
pub const S_SUBHEADING: u8 = 2;
pub const S_BODY: u8 = 3;
pub const S_MONO: u8 = 4;
pub const L_NONE: u8 = 0;
pub const L_BULLET: u8 = 1;
pub const L_DASH: u8 = 2;
pub const L_NUMBER: u8 = 3;
pub const L_CHECK: u8 = 4;
// atributos por caractere: bits 0-3 estilos, bits 4-6 cor do realce (0 = sem, 1..5)
pub const A_BOLD: u8 = 1;
pub const A_ITALIC: u8 = 2;
pub const A_UNDER: u8 = 4;
pub const A_STRIKE: u8 = 8;
pub fn hi_of(a: u8) -> i32 {
    ((a >> 4) & 7) as i32
}
pub fn with_hi(a: u8, h: i32) -> u8 {
    (a & 0x0F) | (((h & 7) as u8) << 4)
}
pub const HI_COUNT: i32 = 5; // roxo, rosa, laranja, menta, azul (Sequoia)
// tipo do parágrafo: texto, linha de tabela (células separadas por TAB) ou anexo (arquivo em `src`, sem texto)
pub const K_TEXT: u8 = 0;
pub const K_ROW: u8 = 1;
pub const K_FILE: u8 = 2;

/// texto em UTF-16 (o editor anda por unidades, como o C++)
pub type WStr = Vec<u16>;

#[derive(Clone, Default, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub struct Para {
    pub text: WStr,
    pub at: Vec<u8>, // um por caractere
    pub style: u8,
    pub list: u8,
    pub indent: u8,
    pub checked: bool,
    pub collapsed: bool,
    pub kind: u8,
    pub src: String, // K_FILE: caminho do arquivo (cópia em Notas\anexos)
}
impl Para {
    pub fn body() -> Para {
        Para { style: S_BODY, ..Default::default() }
    }
}
#[derive(Clone)]
pub struct Snap {
    pub paras: Vec<Para>,
    pub cp: i32,
    pub co: i32,
    pub ap: i32,
    pub ao: i32,
}
#[derive(Default)]
pub struct Note {
    pub id: String,
    pub folder: String,
    pub prev_folder: String,
    pub paras: Vec<Para>,
    pub created: u64,
    pub modified: u64,
    pub deleted: u64,
    pub disk_time: u64,
    pub pinned: bool,
    pub dirty: bool,
    pub undo: Vec<Snap>,
    pub redo: Vec<Snap>,
    pub last_edit_kind: i32,
    pub last_edit_at: u64,
}
fn no_tabs(s: &[u16]) -> String {
    String::from_utf16_lossy(s).replace('\t', " ").chars().take(200).collect()
}
fn first_non_space(t: &[u16]) -> Option<usize> {
    t.iter().position(|&c| c != b' ' as u16 && c != b'\t' as u16)
}
impl Note {
    pub fn title(&self) -> String {
        for p in &self.paras {
            if let Some(a) = first_non_space(&p.text) {
                return no_tabs(&p.text[a..]);
            }
        }
        tr("Nova Nota")
    }
    /// primeira linha de texto depois do título
    pub fn preview(&self) -> String {
        let mut first = true;
        for p in &self.paras {
            let Some(a) = first_non_space(&p.text) else { continue };
            if first {
                first = false;
                continue;
            }
            return no_tabs(&p.text[a..]);
        }
        tr("Nenhum texto adicional")
    }
    pub fn empty(&self) -> bool {
        // um desenho, uma imagem ou uma tabela também são conteúdo: sem isto a nota só com eles era apagada de vez
        self.paras.iter().all(|p| p.kind == K_TEXT && first_non_space(&p.text).is_none())
    }
    pub fn plain_text(&self) -> String {
        self.paras.iter().map(|p| String::from_utf16_lossy(&p.text)).collect::<Vec<_>>().join("\r\n")
    }
}
/// pastas fixas: "math", "todas" (inteligente), "notas", "apagadas", "mac", "rapidas"; as do usuário ficam no iCloud
#[derive(Clone)]
pub struct NFolder {
    pub id: String,
    pub name: String,
    pub sort: i32, // 0 data de edição, 1 data de criação, 2 título
    pub group: bool,
}

pub struct Store {
    pub notes: Vec<Box<Note>>,
    pub folders: Vec<NFolder>,
    pub dir: String,
    pub dir_override: String,
}
static ST: Global<Option<Store>> = Global::new(None);
pub fn store() -> &'static mut Store {
    ST.get().get_or_insert_with(|| Store { notes: Vec::new(), folders: Vec::new(), dir: String::new(), dir_override: String::new() })
}

pub fn now() -> u64 {
    let f = unsafe { comum::windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime() };
    ((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64
}

// ---- serialização: uma linha por parágrafo  "estilo,lista,recuo,marcado,recolhido[,tipo]|atributos|texto"
fn esc(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\n', "\\n").replace('\r', "\\r")
}
fn unesc(s: &str) -> String {
    let mut o = String::new();
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c == '\\' {
            match it.next() {
                Some('n') => o.push('\n'),
                Some('r') => o.push('\r'),
                Some(x) => o.push(x),
                None => o.push('\\'),
            }
        } else {
            o.push(c);
        }
    }
    o
}
pub fn serialize(ps: &[Para]) -> String {
    let mut out = String::new();
    let dir = format!("{}\\", data_dir());
    for p in ps {
        // 6º número = tipo; só escrito quando não é texto (notas comuns ficam iguais)
        out += &if p.kind != K_TEXT { format!("{},{},{},{},{},{}|", p.style, p.list, p.indent, p.checked as i32, p.collapsed as i32, p.kind) } else { format!("{},{},{},{},{}|", p.style, p.list, p.indent, p.checked as i32, p.collapsed as i32) };
        if p.kind == K_FILE {
            // dentro de Notas\anexos fica relativo (a pasta pode mudar)
            let src = if p.src.to_lowercase().starts_with(&dir.to_lowercase()) { p.src[dir.len()..].to_string() } else { p.src.clone() };
            out += &format!("|{}\n", esc(&src));
            continue;
        }
        // atributos em corridas: "aa:n;" (hex do atributo, quantidade)
        let mut i = 0;
        while i < p.at.len() {
            let mut j = i;
            while j < p.at.len() && p.at[j] == p.at[i] {
                j += 1;
            }
            if p.at[i] != 0 || j < p.at.len() {
                out += &format!("{:x}:{};", p.at[i], j - i);
            }
            i = j;
        }
        out += &format!("|{}\n", esc(&String::from_utf16_lossy(&p.text)));
    }
    out
}
pub fn deserialize(s: &str) -> Vec<Para> {
    let mut ps = Vec::new();
    for line in s.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        let Some(b1) = line.find('|') else { continue };
        let Some(b2) = line[b1 + 1..].find('|').map(|x| x + b1 + 1) else { continue };
        let n: Vec<i32> = line[..b1].split(',').map(|x| x.trim().parse().unwrap_or(0)).collect();
        let g = |i: usize, d: i32| n.get(i).copied().unwrap_or(d);
        let mut p = Para {
            style: g(0, 3).clamp(0, 4) as u8,
            list: g(1, 0).clamp(0, 4) as u8,
            indent: g(2, 0).clamp(0, 8) as u8,
            checked: g(3, 0) != 0,
            collapsed: g(4, 0) != 0,
            kind: g(5, 0).clamp(0, 2) as u8,
            text: unesc(&line[b2 + 1..]).encode_utf16().collect(),
            ..Default::default()
        };
        for run in line[b1 + 1..b2].split(';').filter(|r| !r.is_empty()) {
            if let Some((v, c)) = run.split_once(':') {
                if let (Ok(v), Ok(c)) = (u8::from_str_radix(v, 16), c.parse::<usize>()) {
                    p.at.extend(std::iter::repeat(v).take(c));
                }
            }
        }
        if p.kind == K_FILE {
            let t = String::from_utf16_lossy(&p.text);
            p.src = if std::path::Path::new(&t).is_relative() { format!("{}\\{t}", data_dir()) } else { t };
            p.text.clear();
            p.at.clear();
        }
        p.at.resize(p.text.len(), 0);
        ps.push(p);
    }
    if ps.is_empty() {
        ps.push(Para::body());
    }
    ps
}

// ---- arquivos
pub fn data_dir() -> String {
    let st = store();
    if !st.dir.is_empty() {
        return st.dir.clone();
    }
    st.dir = if !st.dir_override.is_empty() { st.dir_override.clone() } else { data_path("Notas").to_string_lossy().to_string() };
    let _ = std::fs::create_dir_all(&st.dir);
    st.dir.clone()
}
fn read_file(path: &str) -> Option<String> {
    let b = std::fs::read(path).ok()?;
    let b = if b.starts_with(&[0xEF, 0xBB, 0xBF]) { &b[3..] } else { &b[..] };
    Some(String::from_utf8_lossy(b).to_string())
}
/// grava num .tmp e troca (nunca deixa um arquivo pela metade)
fn write_file(path: &str, s: &str) -> bool {
    let tmp = format!("{path}.tmp");
    if std::fs::write(&tmp, s.as_bytes()).is_err() {
        return false;
    }
    std::fs::rename(&tmp, path).is_ok()
}
#[test]
fn failed_write_does_not_replace_note() {
    let dir = std::env::temp_dir().join(format!("wacos-notes-failure-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let path = dir.join("previous.nota");
    std::fs::write(&path, "previous").unwrap();
    let blocked = dir.join("previous.nota.tmp");
    std::fs::create_dir(&blocked).unwrap();
    assert!(!write_file(path.to_str().unwrap(), "new"));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "previous");
    std::fs::remove_file(path).unwrap();
    std::fs::remove_dir(blocked).unwrap();
    std::fs::remove_dir(dir).unwrap();
}

fn mtime(path: &str) -> u64 {
    use std::os::windows::fs::MetadataExt;
    std::fs::metadata(path).map(|m| m.last_write_time()).unwrap_or(0)
}
/// lê um .nota (None se estiver estragado ou se já passou 30 dias em Apagadas Recentemente: aí apaga)
fn read_note(path: &str, id: &str, disk_time: u64, folders: &[NFolder]) -> Option<Box<Note>> {
    let txt = read_file(path)?;
    let sep = txt.find("\n---\n")?;
    let mut n = Box::new(Note { id: id.to_string(), disk_time, ..Default::default() });
    for line in txt[..sep].lines() {
        let Some((k, v)) = line.trim_end_matches('\r').split_once('=') else { continue };
        match k {
            "pasta" => n.folder = v.into(),
            "anterior" => n.prev_folder = v.into(),
            "criada" => n.created = v.parse().unwrap_or(0),
            "modificada" => n.modified = v.parse().unwrap_or(0),
            "apagada" => n.deleted = v.parse().unwrap_or(0),
            "fixada" => n.pinned = v == "1",
            _ => {}
        }
    }
    n.paras = deserialize(&txt[sep + 5..]);
    if n.folder.is_empty() || (n.folder != "apagadas" && !folders.iter().any(|f| f.id == n.folder)) {
        n.folder = "notas".into();
    }
    let (t, month) = (now(), 30u64 * 24 * 3600 * 10_000_000);
    if n.folder == "apagadas" && n.deleted > 0 && t > n.deleted && t - n.deleted > month {
        let _ = std::fs::remove_file(path);
        return None;
    }
    Some(n)
}
fn note_files(dir: &str) -> std::io::Result<Vec<(String, String, u64)>> {
    use std::os::windows::fs::MetadataExt;
    let mut files = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let Ok(name) = entry.file_name().into_string() else { continue };
        let Some((id, ext)) = name.rsplit_once('.') else { continue };
        if !ext.eq_ignore_ascii_case("nota") { continue; }
        // Windows supplies this metadata with directory enumeration.
        let meta = entry.metadata()?;
        if meta.is_file() {
            files.push((format!("{dir}\\{name}"), id.to_owned(), meta.last_write_time()));
        }
    }
    Ok(files)
}

pub fn sync(keep: *const Note) -> bool {
    let dir = data_dir();
    sync_dir(store(), &dir, keep)
}

fn sync_dir(st: &mut Store, dir: &str, keep: *const Note) -> bool {
    // Only a complete enumeration can establish that a file was deleted.
    let Ok(files) = note_files(dir) else { return false };
    let mut changed = false;
    let ids: std::collections::HashSet<_> = files.iter().map(|(_, id, _)| id.as_str()).collect();
    let index: std::collections::HashMap<_, _> = st.notes.iter().enumerate()
        .map(|(i, n)| (n.id.clone(), i)).collect();
    for (path, id, timestamp) in &files {
        let idx = index.get(id).copied();
        if let Some(i) = idx {
            if st.notes[i].dirty || std::ptr::eq(&*st.notes[i], keep) || st.notes[i].disk_time == *timestamp {
                continue;
            }
        }
        let Some(n) = read_note(path, id, *timestamp, &st.folders) else { continue };
        match idx {
            None => {
                st.notes.push(n);
                changed = true;
            }
            Some(i) if &*st.notes[i] as *const Note != keep => {
                // a nota aberta no editor não é trocada debaixo do cursor
                let c = &mut st.notes[i];
                c.paras = n.paras;
                c.folder = n.folder;
                c.prev_folder = n.prev_folder;
                c.modified = n.modified;
                c.deleted = n.deleted;
                c.pinned = n.pinned;
                c.disk_time = n.disk_time;
                c.undo.clear();
                c.redo.clear();
                changed = true;
            }
            _ => {}
        }
    }
    // apagadas por fora (Nota Rápida vazia que sumiu ao fechar)
    let antes = st.notes.len();
    st.notes.retain(|n| &**n as *const Note == keep || n.dirty || n.disk_time == 0 || ids.contains(n.id.as_str()));
    changed || st.notes.len() != antes
}
/// a nota aberta foi gravada por outra janela (Nota Rápida e Notas são processos separados): pega o que está no disco
pub fn recarrega(n: &mut Note) -> bool {
    let p = note_path(n);
    if n.dirty || n.disk_time == 0 || mtime(&p) <= n.disk_time {
        return false;
    }
    let t = mtime(&p);
    let Some(d) = read_note(&p, &n.id, t, &store().folders) else { return false };
    n.disk_time = d.disk_time;
    n.paras = d.paras;
    n.folder = d.folder;
    n.prev_folder = d.prev_folder;
    n.modified = d.modified;
    n.deleted = d.deleted;
    n.pinned = d.pinned;
    n.undo.clear();
    n.redo.clear();
    true
}
#[test]
fn activation_preserves_notes_on_scan_failure_and_merges_large_folders() {
    let root = std::env::temp_dir().join(format!("wacos-notes-{}-{}", std::process::id(), now()));
    std::fs::create_dir(&root).unwrap();
    let dir = root.to_str().unwrap();
    let mut st = Store { notes: vec![], folders: vec![], dir: String::new(), dir_override: String::new() };
    for i in 0..5000 {
        std::fs::write(root.join(format!("{i}.nota")), "pasta=notas\n---\n").unwrap();
    }
    assert!(sync_dir(&mut st, dir, std::ptr::null()));
    assert_eq!(st.notes.len(), 5000);
    let start = std::time::Instant::now();
    assert!(!sync_dir(&mut st, dir, std::ptr::null()));
    eprintln!("5000 unchanged notes: {:?}", start.elapsed());
    assert!(!sync_dir(&mut st, root.join("0.nota").to_str().unwrap(), std::ptr::null()));
    assert_eq!(st.notes.len(), 5000);
    let keep = &*st.notes[0] as *const Note;
    st.notes[1].dirty = true;
    for note in &st.notes[..3] {
        std::fs::remove_file(root.join(format!("{}.nota", note.id))).unwrap();
    }
    st.notes[3].disk_time = u64::MAX;
    st.notes[3].pinned = true;
    assert!(sync_dir(&mut st, dir, keep));
    assert_eq!(st.notes.len(), 4999);
    assert!(std::ptr::eq(&*st.notes[0], keep));
    assert!(st.notes[1].dirty);
    assert!(!st.notes[2].pinned);
    for entry in std::fs::read_dir(&root).unwrap() {
        std::fs::remove_file(entry.unwrap().path()).unwrap();
    }
    std::fs::remove_dir(root).unwrap();
}

pub fn attach_dir() -> String {
    let d = format!("{}\\anexos", data_dir());
    let _ = std::fs::create_dir_all(&d);
    d
}
/// anexos ficam com a nota: o arquivo é copiado para Notas\anexos com um prefixo único
pub fn add_attachment(path: &str) -> String {
    let name = path.rsplit(['\\', '/']).next().unwrap_or(path);
    let dst = format!("{}\\{:x}-{name}", attach_dir(), now());
    if std::path::Path::new(&dst).exists() || std::fs::copy(path, &dst).is_err() {
        return String::new();
    }
    dst
}
fn note_path(n: &Note) -> String {
    format!("{}\\{}.nota", data_dir(), n.id)
}
pub fn save_note(n: &mut Note) {
    if !n.dirty {
        return;
    }
    let h = format!("pasta={}\nanterior={}\ncriada={}\nmodificada={}\napagada={}\nfixada={}\n---\n", n.folder, n.prev_folder, n.created, n.modified, n.deleted, n.pinned as i32);
    let p = note_path(n);
    if write_file(&p, &(h + &serialize(&n.paras))) {
        n.dirty = false;
        n.disk_time = mtime(&p);
    }
}
pub fn save_all_dirty() {
    for n in store().notes.iter_mut() {
        save_note(n);
    }
}
pub fn delete_note_file(n: &Note) {
    let _ = std::fs::remove_file(note_path(n));
}
pub fn save_folders() {
    let s: String = store().folders.iter().map(|f| format!("{}\t{}\t{}\t{}\n", f.id, f.name, f.sort, if f.group { "1" } else { "0" })).collect();
    write_file(&format!("{}\\pastas.txt", data_dir()), &s);
}
pub fn find_folder(id: &str) -> Option<&'static mut NFolder> {
    store().folders.iter_mut().find(|f| f.id == id)
}
pub fn folder_name(id: &str) -> String {
    match id {
        "apagadas" => tr("Apagadas Recentemente"),
        "todas" => tr("Todo o iCloud"),
        _ => find_folder(id).map(|f| tr(&f.name)).unwrap_or_else(|| tr("Notas")),
    }
}
static CONTADOR: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
pub fn new_note(folder: &str) -> *mut Note {
    let t = now();
    let c = CONTADOR.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
    // "a primeira linha é o título", como no Mac
    let mut n = Box::new(Note { created: t, modified: t, id: format!("{t:016x}{:02x}", c & 0xFF), folder: folder.into(), ..Default::default() });
    n.paras.push(Para { style: S_TITLE, ..Default::default() });
    let raw: *mut Note = &mut *n;
    store().notes.push(n);
    raw
}
/// apaga de vez (arquivo + memória)
pub fn remove_note(n: *const Note) {
    let st = store();
    if let Some(i) = st.notes.iter().position(|x| &**x as *const Note == n) {
        delete_note_file(&st.notes[i]);
        st.notes.remove(i);
    }
}
pub fn load() {
    let dir = data_dir();
    let files = note_files(&dir);
    if files.is_err() && !store().notes.is_empty() { return; }
    let st = store();
    st.notes.clear();
    st.folders.clear();
    if let Some(s) = read_file(&format!("{dir}\\pastas.txt")) {
        for line in s.lines() {
            let f: Vec<&str> = line.split('\t').collect();
            if f.len() < 2 || f[0].is_empty() {
                continue;
            }
            st.folders.push(NFolder { id: f[0].into(), name: f[1].into(), sort: f.get(2).and_then(|x| x.parse().ok()).unwrap_or(0), group: f.get(3).map(|x| *x != "0").unwrap_or(true) });
        }
    }
    // pastas fixas sempre existem
    let ensure = |id: &str, name: &str, front: bool| {
        if find_folder(id).is_some() {
            return;
        }
        let f = NFolder { id: id.into(), name: name.into(), sort: 0, group: true };
        if front {
            store().folders.insert(0, f);
        } else {
            store().folders.push(f);
        }
    };
    ensure("notas", "Notas", true);
    ensure("math", "Notas Matemáticas", true);
    ensure("rapidas", "Notas Rápidas", false);
    ensure("mac", "Notas", false);
    let st = store();
    for (path, id, timestamp) in files.unwrap_or_default() {
        if let Some(n) = read_note(&path, &id, timestamp, &st.folders) {
            st.notes.push(n);
        }
    }
}

// ---- Notas Matemáticas: resultado depois de "=" e variáveis destacadas
#[derive(Clone, Default)]
pub struct MathLine {
    pub math: bool,
    pub result: String,
    pub vars: Vec<(i32, i32)>, // (início, tamanho) das variáveis no texto
}
#[derive(Clone, Copy, PartialEq)]
enum TK {
    Num,
    Id,
    Op,
    LP,
    RP,
    End,
    Bad,
}
#[derive(Clone)]
struct Tok {
    k: TK,
    v: f64,
    s: String,
    op: char,
    pos: i32,
    len: i32,
}
fn tok(k: TK, pos: i32) -> Tok {
    Tok { k, v: 0.0, s: String::new(), op: '\0', pos, len: 0 }
}
fn is_id_start(c: char) -> bool {
    c.is_alphabetic() || c == '_'
}
fn is_id_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}
/// número em pt-BR ou en: "1.500", "1500,5", "1,800" (milhar), "2.5"
fn parse_number(s: &[char], i: &mut usize, virgula: bool) -> f64 {
    let mut raw = String::new();
    while *i < s.len() && (s[*i].is_ascii_digit() || ((s[*i] == '.' || s[*i] == ',') && *i + 1 < s.len() && s[*i + 1].is_ascii_digit())) {
        raw.push(s[*i]);
        *i += 1;
    }
    let (ld, lc) = (raw.rfind('.'), raw.rfind(','));
    let dec = match (ld, lc) {
        (Some(d), Some(c)) => Some(if d > c { '.' } else { ',' }),
        _ => {
            let c = if ld.is_some() { Some('.') } else if lc.is_some() { Some(',') } else { None };
            c.and_then(|c| {
                let cnt = raw.matches(c).count();
                let last = raw.rfind(c).unwrap();
                // "0,125" nunca é milhar, nem o separador decimal do idioma: "1,125" em turco é 1,125
                let tres = raw.len() - last - 1 == 3 && last <= 3 && &raw[..last] != "0" && (c == ',') != virgula;
                let milhar = cnt > 1 || tres;
                (!milhar).then_some(c)
            })
        }
    };
    let num: String = raw.chars().filter_map(|c| if c.is_ascii_digit() { Some(c) } else if Some(c) == dec { Some('.') } else { None }).collect();
    num.parse().unwrap_or(0.0)
}
fn lex(s: &[char], start: usize, end: usize) -> Vec<Tok> {
    let mut t = Vec::new();
    let mut i = start;
    while i < end {
        let c = s[i];
        if c == ' ' || c == '\t' || c == '\u{A0}' {
            i += 1;
            continue;
        }
        let pos = i as i32;
        if c == 'R' && i + 1 < s.len() && s[i + 1] == '$' {
            i += 2; // R$ 10
            continue;
        }
        if matches!(c, '$' | '€' | '£') {
            i += 1;
            t.push(Tok { op: '$', len: 1, ..tok(TK::Op, pos) });
            continue;
        }
        if c.is_ascii_digit() {
            let mut v = parse_number(s, &mut i, idioma::decimal_comma());
            if i < end && s[i] == '%' {
                v /= 100.0;
                i += 1;
            }
            t.push(Tok { v, len: i as i32 - pos, ..tok(TK::Num, pos) });
            continue;
        }
        if is_id_start(c) {
            while i < end && is_id_char(s[i]) {
                i += 1;
            }
            t.push(Tok { s: s[pos as usize..i].iter().collect(), len: i as i32 - pos, ..tok(TK::Id, pos) });
            continue;
        }
        if c == '(' || c == ')' {
            t.push(tok(if c == '(' { TK::LP } else { TK::RP }, pos));
            i += 1;
            continue;
        }
        let op = match c {
            '+' => '+',
            '-' | '−' | '–' => '-',
            '*' | '×' | '⋅' | '·' => '*',
            '/' | '÷' => '/',
            '^' => '^',
            '√' => 'r',
            _ => {
                t.push(tok(TK::Bad, pos));
                return t;
            }
        };
        t.push(Tok { op, ..tok(TK::Op, pos) });
        i += 1;
    }
    t.push(tok(TK::End, end as i32));
    t
}
struct Parser<'a> {
    t: &'a [Tok],
    i: usize,
    vars: &'a HashMap<String, f64>,
    ok: bool,
    money: bool,
    used_op: bool,
    hits: Vec<(i32, i32)>,
}
impl<'a> Parser<'a> {
    fn is_op(&self, o: char) -> bool {
        self.t[self.i].k == TK::Op && self.t[self.i].op == o
    }
    fn expr(&mut self) -> f64 {
        let mut v = self.term();
        while self.ok && (self.is_op('+') || self.is_op('-')) {
            let o = self.t[self.i].op;
            self.i += 1;
            self.used_op = true;
            let r = self.term();
            v = if o == '+' { v + r } else { v - r };
        }
        v
    }
    fn term(&mut self) -> f64 {
        let mut v = self.pow();
        loop {
            if !self.ok {
                return v;
            }
            let k = &self.t[self.i];
            if self.is_op('*') || self.is_op('/') {
                let o = k.op;
                self.i += 1;
                self.used_op = true;
                let r = self.pow();
                v = if o == '*' { v * r } else { v / r };
                continue;
            }
            if k.k == TK::Id && k.s.to_lowercase() == "x" && !self.vars.contains_key("x") {
                self.i += 1; // 2 x 3
                self.used_op = true;
                v *= self.pow();
                continue;
            }
            if k.k == TK::LP || (k.k == TK::Id && self.vars.contains_key(&k.s.to_lowercase())) {
                self.used_op = true; // 2(3) / 2 largura
                v *= self.pow();
                continue;
            }
            return v;
        }
    }
    fn pow(&mut self) -> f64 {
        let b = self.unary();
        if self.ok && self.is_op('^') {
            self.i += 1;
            self.used_op = true;
            let e = self.pow();
            return b.powf(e);
        }
        b
    }
    fn unary(&mut self) -> f64 {
        for (o, f) in [('-', -1.0), ('+', 1.0)] {
            if self.is_op(o) {
                self.i += 1;
                return f * self.unary();
            }
        }
        if self.is_op('$') {
            self.i += 1;
            self.money = true;
            return self.unary();
        }
        if self.is_op('r') {
            self.i += 1;
            self.used_op = true;
            return self.unary().sqrt();
        }
        self.atom()
    }
    fn atom(&mut self) -> f64 {
        let k = self.t[self.i].clone();
        match k.k {
            TK::Num => {
                self.i += 1;
                return k.v;
            }
            TK::LP => {
                self.i += 1;
                let v = self.expr();
                if self.t[self.i].k == TK::RP {
                    self.i += 1;
                } else {
                    self.ok = false;
                }
                return v;
            }
            TK::Id => {
                let n = k.s.to_lowercase();
                let f: Option<fn(f64) -> f64> = match n.as_str() {
                    "sqrt" | "raiz" => Some(f64::sqrt),
                    "sin" | "sen" => Some(f64::sin),
                    "cos" => Some(f64::cos),
                    "tan" => Some(f64::tan),
                    "ln" => Some(f64::ln),
                    "log" => Some(f64::log10),
                    "abs" => Some(f64::abs),
                    _ => None,
                };
                if let Some(f) = f.filter(|_| self.t[self.i + 1].k == TK::LP) {
                    self.i += 1;
                    self.used_op = true;
                    return f(self.atom());
                }
                if n == "pi" || n == "π" {
                    self.i += 1;
                    return std::f64::consts::PI;
                }
                if let Some(v) = self.vars.get(&n) {
                    self.hits.push((k.pos, k.len));
                    self.i += 1;
                    self.used_op = true;
                    return *v;
                }
            }
            _ => {}
        }
        self.ok = false;
        0.0
    }
}
/// número no formato do Brasil: 1.800 / 2,5 / 0,333333
fn format_num(v: f64, money: bool) -> String {
    if !v.is_finite() {
        return tr("Erro");
    }
    let s = if money {
        format!("{v:.2}")
    } else if v.abs() >= 1e15 {
        format!("{v:e}")
    } else {
        let s = format!("{v:.10}");
        let s = s.trim_end_matches('0');
        s.trim_end_matches('.').to_string()
    };
    let neg = s.starts_with('-');
    let s = s.trim_start_matches('-');
    let (ip, fp) = s.split_once('.').unwrap_or((s, ""));
    let mut ip = ip.to_string();
    if !ip.contains('e') {
        let mut k = ip.len() as i32 - 3;
        while k > 0 {
            ip.insert(k as usize, '.');
            k -= 3;
        }
    }
    format!("{}{}{ip}{}", if neg { "-" } else { "" }, if money { "R$ " } else { "" }, if fp.is_empty() { String::new() } else { format!(",{fp}") })
}
pub fn eval_math(ps: &[Para]) -> Vec<MathLine> {
    let mut out = vec![MathLine::default(); ps.len()];
    let mut vars: HashMap<String, f64> = HashMap::new();
    for (li, p) in ps.iter().enumerate() {
        // índices em UTF-16, como o editor (os caracteres fora do BMP contam 2)
        let s: Vec<char> = String::from_utf16_lossy(&p.text).chars().collect();
        if s.is_empty() || s.len() > 400 || p.style == S_MONO || s.iter().any(|c| c.len_utf16() > 1) {
            continue;
        }
        let m = &mut out[li];
        let mut end = s.len();
        while end > 0 && (s[end - 1] == ' ' || s[end - 1] == '\t') {
            end -= 1;
        }
        let wants = end > 0 && s[end - 1] == '=';
        let expr_end = if wants { end - 1 } else { end };
        // "nome = expr": a variável
        let (mut start, mut def_name, mut def) = (0usize, String::new(), (-1, 0));
        let mut i = 0;
        while i < s.len() && (s[i] == ' ' || s[i] == '\t') {
            i += 1;
        }
        let a = i;
        if i < s.len() && is_id_start(s[i]) {
            while i < s.len() && is_id_char(s[i]) {
                i += 1;
            }
            let id_end = i;
            while i < s.len() && s[i] == ' ' {
                i += 1;
            }
            if i < expr_end && s[i] == '=' {
                def_name = s[a..id_end].iter().collect::<String>().to_lowercase();
                def = (a as i32, (id_end - a) as i32);
                start = i + 1;
            }
        }
        if start >= expr_end && !wants {
            continue;
        }
        let toks = lex(&s, start, expr_end);
        if toks.last().map(|t| t.k) != Some(TK::End) || toks.len() == 1 {
            continue;
        }
        let mut pr = Parser { t: &toks, i: 0, vars: &vars, ok: true, money: false, used_op: false, hits: Vec::new() };
        let v = pr.expr();
        if !pr.ok || toks[pr.i].k != TK::End {
            continue;
        }
        let (used, money, hits) = (pr.used_op, pr.money, std::mem::take(&mut pr.hits));
        if !def_name.is_empty() {
            vars.insert(def_name.clone(), v);
            m.math = true;
            m.vars.push(def);
        }
        if wants && (used || !def_name.is_empty() || !hits.is_empty()) {
            m.math = true;
            m.result = format_num(v, money);
        }
        if m.math {
            m.vars.extend(hits);
        }
    }
    out
}

#[cfg(test)]
mod testes {
    use super::*;
    fn linha(s: &str) -> Para {
        Para { text: s.encode_utf16().collect(), at: vec![0; s.encode_utf16().count()], ..Para::body() }
    }
    #[test]
    fn tres_casas_decimais() {
        let n = |t: &str, virgula| parse_number(&t.chars().collect::<Vec<_>>(), &mut 0, virgula);
        assert_eq!(n("0,125", true), 0.125);
        assert_eq!(n("0.125", true), 0.125);
        assert_eq!(n("1,125", true), 1.125);
        assert_eq!(n("1.500", true), 1500.0);
        assert_eq!(n("1,500", false), 1500.0);
        assert_eq!(n("1.500.000", true), 1500000.0);
        assert_eq!(n("1.234,567", true), 1234.567);
    }
    #[test]
    fn matematica() {
        let ps = vec![linha("largura = 1.500"), linha("2 largura ="), linha("10% x 200 ="), linha("1,5 + 2 =")];
        let m = eval_math(&ps);
        // "1.500" é milhar só onde a vírgula é o separador decimal; em inglês é 1,5
        assert_eq!(m[1].result, if idioma::decimal_comma() { "3.000" } else { "3" });
        assert_eq!(m[2].result, "20");
        assert_eq!(m[3].result, "3,5");
    }
    #[test]
    fn nota_so_com_anexo_nao_e_vazia() {
        let nota = |paras| Note { paras, ..Default::default() };
        assert!(nota(vec![linha(""), linha("  ")]).empty());
        assert!(!nota(vec![linha(""), Para { kind: K_FILE, ..linha("") }]).empty());
        assert!(!nota(vec![Para { kind: K_ROW, ..linha("") }]).empty());
        assert!(!nota(vec![linha("a")]).empty());
    }
    #[test]
    fn serializa() {
        let mut p = linha("Olá\tmundo");
        p.at[0] = A_BOLD;
        let s = serialize(&[p.clone()]);
        assert_eq!(deserialize(&s)[0], p);
    }
}
