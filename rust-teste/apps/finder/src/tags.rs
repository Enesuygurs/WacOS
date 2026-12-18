//! tags.cpp: etiquetas coloridas, como no Finder. Ficam gravadas no próprio arquivo, num fluxo alternativo do NTFS
//! ("arquivo:Arquivos.Etiquetas"), o equivalente aos atributos estendidos do Mac. Gravar o fluxo mudaria a data de
//! modificação; as datas originais são restauradas. Um índice em %APPDATA%\Arquivos\etiquetas.txt guarda onde há
//! etiquetas, para a barra lateral listar todos os itens de uma cor sem varrer o disco.
use std::collections::BTreeMap;

use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Storage::FileSystem::*;
use comum::{pc, wz, Global};

pub const COUNT: usize = 7;
pub const NAMES: [&str; COUNT] = ["Vermelho", "Laranja", "Amarelo", "Verde", "Azul", "Roxo", "Cinza"];
static COLORS: Global<[u32; COUNT]> = Global::new([0xFF453A, 0xFF9F0A, 0xFFD60A, 0x30D158, 0x0A84FF, 0xBF5AF2, 0x98989D]);
/// Tahoe: as cores do sistema do macOS 26 são mais vivas (claro/escuro)
pub fn tema(tahoe: bool, dark: bool) {
    const SEQ: [u32; COUNT] = [0xFF453A, 0xFF9F0A, 0xFFD60A, 0x30D158, 0x0A84FF, 0xBF5AF2, 0x98989D];
    const TH: [[u32; COUNT]; 2] = [[0xFF383C, 0xFF8D28, 0xFFCC00, 0x34C759, 0x0088FF, 0xCB30E0, 0x8E8E93], [0xFF4245, 0xFF9230, 0xFFD600, 0x30D158, 0x0091FF, 0xDB34F2, 0x98989D]];
    *COLORS.get() = if tahoe { TH[dark as usize] } else { SEQ };
}
pub fn color(i: usize) -> u32 {
    COLORS.get()[i]
}
static INDEX: Global<Option<BTreeMap<String, (u32, String)>>> = Global::new(None);
fn index_file() -> std::path::PathBuf {
    let d = std::path::PathBuf::from(std::env::var("APPDATA").unwrap_or_default()).join("Arquivos");
    let _ = std::fs::create_dir_all(&d);
    d.join("etiquetas.txt")
}
fn index() -> &'static mut BTreeMap<String, (u32, String)> {
    INDEX.get().get_or_insert_with(|| {
        let mut m = BTreeMap::new();
        for l in comum::app2d::read_lines(&index_file()) {
            if let Some((n, p)) = l.split_once('\t') {
                m.insert(p.to_lowercase(), (n.trim().parse().unwrap_or(0), p.to_string()));
            }
        }
        m
    })
}
fn save_index() {
    let l: Vec<String> = index().values().filter(|v| v.0 != 0).map(|(m, p)| format!("{m}\t{p}")).collect();
    comum::app2d::write_lines(&index_file(), &l);
}
/// só discos locais (fluxos em rede são lentos ou não existem)
fn supported(path: &str) -> bool {
    let b = path.as_bytes();
    if b.len() < 3 || b[1] != b':' {
        return false;
    }
    let root = wz(&format!("{}:\\", b[0] as char));
    let t = unsafe { GetDriveTypeW(pc(&root)) };
    t == 3 || t == 2 // DRIVE_FIXED, DRIVE_REMOVABLE
}
/// máscara de bits (bit n = etiqueta n)
pub fn read(path: &str) -> u32 {
    if !supported(path) {
        return 0;
    }
    match std::fs::read(format!("{path}:Arquivos.Etiquetas")) {
        Ok(b) => String::from_utf8_lossy(&b).trim().parse::<u32>().unwrap_or(0) & ((1 << COUNT) - 1),
        Err(_) => 0,
    }
}
/// preserva as datas do arquivo
pub fn write(path: &str, mask: u32) -> bool {
    if !supported(path) {
        return false;
    }
    let pw = wz(path);
    unsafe {
        let main = CreateFileW(pc(&pw), (FILE_READ_ATTRIBUTES | FILE_WRITE_ATTRIBUTES).0, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, None, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS, None).ok();
        let (mut c, mut a, mut m) = (FILETIME::default(), FILETIME::default(), FILETIME::default());
        let have = main.map(|h| GetFileTime(h, Some(&mut c), Some(&mut a), Some(&mut m)).is_ok()).unwrap_or(false);
        let stream = format!("{path}:Arquivos.Etiquetas");
        let ok = if mask == 0 {
            match std::fs::remove_file(&stream) {
                Ok(_) => true,
                Err(e) => e.kind() == std::io::ErrorKind::NotFound,
            }
        } else {
            std::fs::write(&stream, mask.to_string()).is_ok()
        };
        if let Some(h) = main {
            if have {
                let _ = SetFileTime(h, Some(&c), Some(&a), Some(&m));
            }
            let _ = CloseHandle(h);
        }
        if !ok {
            return false;
        }
    }
    if mask != 0 {
        index().insert(path.to_lowercase(), (mask, path.into()));
    } else {
        index().remove(&path.to_lowercase());
    }
    save_index();
    true
}
/// snapshot thread-safe do índice para verificação fora da thread da UI
pub fn snapshot() -> Vec<(String, u32)> {
    index().values().map(|(m, p)| (p.clone(), *m)).collect()
}
/// aplica no índice (na thread da UI) o resultado da verificação feita em fundo
pub fn reconcile_index(updates: &[(String, u32)]) {
    if updates.is_empty() {
        return;
    }
    let idx = index();
    let mut changed = false;
    for (path, real) in updates {
        let k = path.to_lowercase();
        if *real == 0 {
            if idx.remove(&k).is_some() {
                changed = true;
            }
        } else if let Some(entry) = idx.get_mut(&k) {
            if entry.0 != *real {
                entry.0 = *real;
                changed = true;
            }
        }
    }
    if changed {
        save_index();
    }
}
/// verifica fora da thread da UI os caminhos com a etiqueta `tag`, devolvendo (casados, atualizacoes_do_indice)
pub fn verify_tagged_snapshot(tag: usize, snap: Vec<(String, u32)>, cancelled: &dyn Fn() -> bool) -> (Vec<String>, Vec<(String, u32)>) {
    let mut out = Vec::new();
    let mut updates = Vec::new();
    let bit = 1u32 << tag;
    for (path, mask) in snap {
        if cancelled() {
            break;
        }
        let real = if std::path::Path::new(&path).exists() { read(&path) } else { 0 };
        if real != mask {
            updates.push((path.clone(), real));
        }
        if real & bit != 0 {
            out.push(path);
        }
    }
    (out, updates)
}
/// todos os itens com a etiqueta (pelo índice), conferindo no próprio arquivo
pub fn tagged(tag: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut changed = false;
    let keys: Vec<String> = index().keys().cloned().collect();
    for k in keys {
        let (mask, path) = index()[&k].clone();
        let real = if std::path::Path::new(&path).exists() { read(&path) } else { 0 };
        if real != mask {
            changed = true;
            if real == 0 {
                index().remove(&k);
                continue;
            }
            index().get_mut(&k).unwrap().0 = real;
        }
        if real & (1 << tag) != 0 {
            out.push(path);
        }
    }
    if changed {
        save_index();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verify_tagged_snapshot_handles_missing_and_cancel() {
        let missing = std::env::temp_dir()
            .join(format!("__wacos_nonexistent_{}__.txt", std::process::id()))
            .to_string_lossy()
            .into_owned();
        let snap = vec![(missing.clone(), 1u32 << 2), ("C:\\__missing_two__.txt".into(), 1u32 << 2)];
        let (matched, updates) = verify_tagged_snapshot(2, snap.clone(), &|| false);
        assert!(matched.is_empty());
        assert_eq!(updates.len(), 2);
        assert_eq!(updates[0], (missing, 0));

        let (matched_c, updates_c) = verify_tagged_snapshot(2, snap, &|| true);
        assert!(matched_c.is_empty());
        assert!(updates_c.is_empty());
    }
}
