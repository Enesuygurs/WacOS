//! Porte de src\comum\ajustes_arquivo.h (namespace ajarq): o %APPDATA%\Shell\ajustes.txt.
//!
//! Mesmo formato que o C++ lê e grava: UTF-8 com BOM, uma linha `chave=valor` por ajuste, linhas com `#` no começo
//! ou sem `=` ficam de fora, espaços no fim da linha são cortados. As duas armadilhas do C++ somem sozinhas aqui:
//! - linha de qualquer tamanho: `String` não tem o limite de 512/1024 do fgetws;
//! - gravação atômica: grava num `.tmp` e troca com `std::fs::rename`, que no Windows é MoveFileExW com
//!   MOVEFILE_REPLACE_EXISTING (o mesmo que o C++ faz à mão), com as mesmas 5 tentativas.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::windows::core::PCWSTR;
use crate::windows::Win32::Foundation::{CloseHandle, HANDLE};
use crate::windows::Win32::System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject};

const BOM: char = '\u{feff}';
/// Bound UI waits. Never publish an unlocked read-modify-write.
const TEMPO_TRAVA_MS: u32 = 250;
static CONTADOR_TEMP: AtomicU64 = AtomicU64::new(0);

struct TravaAjustes(HANDLE);

impl Drop for TravaAjustes {
    fn drop(&mut self) {
        unsafe {
            let _ = ReleaseMutex(self.0);
            let _ = CloseHandle(self.0);
        }
    }
}

/// registro para o depurador (DebugView): o comum não tem o log do Shell, e uma caixa de mensagem travaria quem grava
fn avisar(msg: &str) {
    let w: Vec<u16> = format!("WacOS ajustes: {msg}\n\0").encode_utf16().collect();
    unsafe { crate::windows::Win32::System::Diagnostics::Debug::OutputDebugStringW(PCWSTR(w.as_ptr())) };
}

/// A trava abandonada também é adquirida: como a gravação troca um arquivo completo de uma vez,
/// ler de novo depois de obter a trava recupera o estado anterior ou o estado novo, sem aceitar um parcial.
fn travar_ajustes() -> io::Result<TravaAjustes> {
    travar("Local\\WacOS_Ajustes_Lock\0", TEMPO_TRAVA_MS)
}

pub fn com_trava_nomeada<T, F: FnOnce() -> T>(nome: &str, espera_ms: u32, f: F) -> io::Result<T> {
    let _trava = travar(nome, espera_ms)?;
    Ok(f())
}

fn travar(nome: &str, espera_ms: u32) -> io::Result<TravaAjustes> {
    let nome: Vec<u16> = nome.encode_utf16().chain(std::iter::once(0)).collect();
    let h = match unsafe { CreateMutexW(None, false, PCWSTR(nome.as_ptr())) } {
        Ok(h) => h,
        Err(e) => {
            avisar(&format!("trava não criada ({e})"));
            return Err(io::Error::other(e.to_string()));
        }
    };
    let espera = unsafe { WaitForSingleObject(h, espera_ms) }.0;
    match espera {
        0 | 0x80 => Ok(TravaAjustes(h)), // WAIT_OBJECT_0 ou WAIT_ABANDONED; em ambos somos donos.
        _ => {
            let erro = if espera == 0x102 { "outro processo segura a trava".to_string() } else { io::Error::last_os_error().to_string() };
            unsafe {
                let _ = CloseHandle(h);
            }
            avisar(&format!("sem a trava em {espera_ms} ms ({erro})"));
            let kind = if espera == 0x102 { io::ErrorKind::TimedOut } else { io::ErrorKind::Other };
            Err(io::Error::new(kind, erro))
        }
    }
}


pub const FINDER_INSTANT_SEARCH: &str = "finder_busca_instantanea";

/// `%APPDATA%\Shell\ajustes.txt` (o mesmo caminho do Shell). None se a variável não existir.
pub fn caminho_padrao() -> Option<PathBuf> {
    let appdata = std::env::var_os("APPDATA")?;
    Some(PathBuf::from(appdata).join("Shell").join("ajustes.txt"))
}

/// Interpreta o texto inteiro do arquivo (igual ao ajarq::Ler). Separado da leitura para dar para testar sem disco.
pub fn interpretar(texto: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let texto = texto.strip_prefix(BOM).unwrap_or(texto);
    for linha in texto.lines() {
        // lines() já tira o \n e o \r do fim; o C++ ainda corta os espaços do fim
        let s = linha.trim_end_matches(' ');
        if s.is_empty() || s.starts_with('#') {
            continue;
        }
        if let Some(eq) = s.find('=') {
            out.insert(s[..eq].to_string(), s[eq + 1..].to_string());
        }
    }
    out
}

/// relogio_formato (issue #43) para os apps: "12", "24" ou "auto" (o formato do Windows). O mesmo que o Shell usa na
/// barra de menus (shell::hora12); lido do ajustes.txt no máximo a cada 5 s.
pub fn hora12() -> bool {
    use std::sync::Mutex;
    static C: Mutex<(u64, bool)> = Mutex::new((0, false));
    let agora = unsafe { crate::windows::Win32::System::SystemInformation::GetTickCount64() };
    let mut c = C.lock().unwrap_or_else(|e| e.into_inner());
    if c.0 != 0 && agora.wrapping_sub(c.0) < 5000 {
        return c.1;
    }
    let formato = caminho_padrao().and_then(|p| ler(&p).ok()).and_then(|m| m.get("relogio_formato").cloned()).unwrap_or_default();
    let v = match formato.as_str() {
        "12" => true,
        "24" => false,
        _ => {
            let mut b = [0u16; 80];
            let n = unsafe { crate::windows::Win32::Globalization::GetLocaleInfoEx(PCWSTR::null(), crate::windows::Win32::Globalization::LOCALE_STIMEFORMAT, Some(&mut b)) };
            String::from_utf16_lossy(&b[..(n.max(1) as usize - 1).min(b.len())]).contains('h')
        }
    };
    *c = (agora.max(1), v);
    v
}
/// "14:05" ou "2:05 PM" conforme hora12()
pub fn hora_curta(hora: u16, minuto: u16) -> String {
    if !hora12() {
        return format!("{hora:02}:{minuto:02}");
    }
    let h = match hora % 12 {
        0 => 12,
        x => x,
    };
    format!("{h}:{minuto:02} {}", if hora < 12 { "AM" } else { "PM" })
}
/// Lê o arquivo. Err se não abriu (o C++ devolve false). Bytes que não são UTF-8 viram U+FFFD em vez de falhar
/// (o C++ com ccs=UTF-8 também não para no meio).
pub fn ler(caminho: &Path) -> io::Result<BTreeMap<String, String>> {
    let bytes = std::fs::read(caminho)?;
    Ok(interpretar(&String::from_utf8_lossy(&bytes)))
}

/// O texto que o ajarq::Gravar escreveria (BOM + `chave=valor\n`, em ordem de chave como o std::map).

pub fn serializar(m: &BTreeMap<String, String>) -> String {
    let mut s = String::with_capacity(m.len() * 24 + 3);
    s.push(BOM);
    for (k, v) in m {
        s.push_str(k);
        s.push('=');
        s.push_str(v);
        s.push('\n');
    }
    s
}

/// Executa `f` sob a trava entre processos dos arquivos de ajustes/configuração.
pub fn com_trava<T, F: FnOnce() -> T>(f: F) -> io::Result<T> {
    let _trava = travar_ajustes()?;
    Ok(f())
}

/// Gravação atômica genérica sem trava entre processos: arquivo temporário único + sync + troca com novas tentativas.
pub fn gravar_texto_atomico_sem_trava(caminho: &Path, dados: &[u8]) -> io::Result<()> {
    let nome = caminho.file_name().unwrap_or_else(|| OsStr::new("ajustes.txt"));
    let pasta = caminho.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
    let (tmp, mut arquivo) = loop {
        let mut nome_tmp = nome.to_os_string();
        let seq = CONTADOR_TEMP.fetch_add(1, Ordering::Relaxed);
        nome_tmp.push(format!(".{}.{}.tmp", std::process::id(), seq));
        let tmp = pasta.join(nome_tmp);
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&tmp) {
            Ok(f) => break (tmp, f),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    };
    if let Err(e) = arquivo.write_all(dados).and_then(|_| arquivo.sync_all()) {
        drop(arquivo);
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    drop(arquivo);
    let mut ultimo = None;
    for _ in 0..5 {
        match std::fs::rename(&tmp, caminho) {
            Ok(()) => return Ok(()),
            Err(e) => {
                ultimo = Some(e);
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }
    }
    let _ = std::fs::remove_file(&tmp);
    Err(ultimo.unwrap())
}

/// Gravação atômica sob `WacOS_Ajustes_Lock` (para `ajustes.txt` e `Abrir Com`).
pub fn gravar_texto_atomico(caminho: &Path, dados: &[u8]) -> io::Result<()> {
    let _trava = travar_ajustes()?;
    gravar_texto_atomico_sem_trava(caminho, dados)
}

/// Gravação atômica (porte do ajarq::Gravar / GravarTexto), protegida contra gravações simultâneas.

pub fn gravar(caminho: &Path, m: &BTreeMap<String, String>) -> io::Result<()> {
    let dados = serializar(m);
    gravar_texto_atomico(caminho, dados.as_bytes())
}

/// Lê, altera e grava sob uma única trava entre processos.
pub fn atualizar<F: FnOnce(&mut BTreeMap<String, String>)>(caminho: &Path, f: F) -> io::Result<()> {
    atualizar_lendo(caminho, f).map(|_| ())
}

/// Como `atualizar`, e devolve o mapa gravado: quem guarda uma cópia na memória fica com o
/// arquivo atual sem lê-lo de novo.
pub fn atualizar_lendo<F: FnOnce(&mut BTreeMap<String, String>)>(caminho: &Path, f: F) -> io::Result<BTreeMap<String, String>> {
    let _trava = travar_ajustes()?;
    let mut m = match ler(caminho) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => BTreeMap::new(),
        Err(e) => return Err(e),
    };
    f(&mut m);
    // O mutex do Windows é recursivo: gravar mantém o mesmo contrato para quem o chama diretamente.
    gravar(caminho, &m)?;
    Ok(m)
}

/// Como `atualizar`, mas usa `fallback` se a leitura do disco falhar (ex.: arquivo em uso momentâneo).
pub fn atualizar_ou<F: FnOnce(&mut BTreeMap<String, String>), G: FnOnce() -> BTreeMap<String, String>>(
    caminho: &Path,
    fallback: G,
    f: F,
) -> io::Result<()> {
    let _trava = travar_ajustes()?;
    let mut m = ler(caminho).unwrap_or_else(|_| fallback());
    f(&mut m);
    gravar(caminho, &m)
}

/// Atalho igual ao shell::Setting(chave, padrão).
pub fn valor<'a>(m: &'a BTreeMap<String, String>, chave: &str, padrao: &'a str) -> &'a str {
    m.get(chave).map(String::as_str).unwrap_or(padrao)
}

pub const VOLUME_PASSO: &str = "volume_passo";
pub const VOLUME_PASSO_MAX: u8 = 100;

/// Passo em pontos percentuais. Zero ou um valor inválido mantém o padrão.
pub fn volume_passo(valor: &str) -> Option<u8> {
    valor.trim().parse().ok().filter(|passo| (1..=VOLUME_PASSO_MAX).contains(passo))
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn valida_passo_do_volume() {
        assert_eq!(volume_passo("1"), Some(1));
        assert_eq!(volume_passo(" 5 "), Some(5));
        assert_eq!(volume_passo("100"), Some(100));
        for invalido in ["", "0", "101", "-1", "1.5", "NaN"] {
            assert_eq!(volume_passo(invalido), None);
        }
    }

    #[test]
    fn le_como_o_cpp() {
        let t = "\u{feff}golden_gate=1\r\n# comentario=x\nsem_igual\nbarra_fundo=0   \nvazio=\napps_ordem=a|b=c\n";
        let m = interpretar(t);
        assert_eq!(m.get("golden_gate").unwrap(), "1");
        assert_eq!(m.get("barra_fundo").unwrap(), "0");
        assert_eq!(m.get("vazio").unwrap(), "");
        assert_eq!(m.get("apps_ordem").unwrap(), "a|b=c"); // só o primeiro = separa
        assert!(!m.contains_key("# comentario"));
        assert!(!m.contains_key("sem_igual"));
        assert_eq!(m.len(), 4);
    }

    #[test]
    fn linha_longa_nao_corta() {
        let lista: Vec<String> = (0..400).map(|i| format!("App número {i}")).collect();
        let t = format!("apps_ordem={}\n", lista.join("|"));
        assert!(t.len() > 4000);
        let m = interpretar(&t);
        assert_eq!(m["apps_ordem"].split('|').count(), 400);
    }

    #[test]
    fn grava_e_rele_numa_pasta_temporaria() {
        let dir = std::env::temp_dir().join(format!("wacos-rust-teste-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("ajustes.txt");
        let mut m = BTreeMap::new();
        m.insert("idioma".to_string(), "pt-BR".to_string());
        m.insert("acentuação".to_string(), "ção ã é".to_string());
        gravar(&p, &m).unwrap();
        let bytes = std::fs::read(&p).unwrap();
        assert_eq!(&bytes[..3], &[0xEF, 0xBB, 0xBF]); // BOM, como o "w, ccs=UTF-8"
        assert_eq!(ler(&p).unwrap(), m);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn atualizar_preserva_alteracoes_de_threads_concorrentes() {
        let dir = std::env::temp_dir().join(format!("wacos-rust-ajustes-concorrentes-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("ajustes.txt");
        let threads: Vec<_> = (0..8)
            .map(|i| {
                let p = p.clone();
                std::thread::spawn(move || {
                    atualizar(&p, |m| {
                        m.insert(format!("chave_{i}"), i.to_string());
                    })
                    .unwrap();
                })
            })
            .collect();
        for t in threads {
            t.join().unwrap();
        }
        let m = ler(&p).unwrap();
        assert_eq!(m.len(), 8);
        for i in 0..8 {
            assert_eq!(m[&format!("chave_{i}")], i.to_string());
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

pub const BARRA_BATERIA_ESTILO: &str = "barra_bateria_estilo";

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum EstiloBateria {
    Interno,
    Separado,
    Icone,
}

impl EstiloBateria {
    pub const OPCOES: [Self; 3] = [Self::Interno, Self::Separado, Self::Icone];

    /// sem escolha guardada fica o visual de antes: a porcentagem dentro no Golden Gate, só o ícone nos outros temas
    pub fn ler(valor: &str, golden: bool) -> Self {
        match valor {
            "interno" => Self::Interno,
            "separado" => Self::Separado,
            "icone" => Self::Icone,
            _ if golden => Self::Interno,
            _ => Self::Icone,
        }
    }

    pub fn valor(self) -> &'static str {
        match self {
            Self::Interno => "interno",
            Self::Separado => "separado",
            Self::Icone => "icone",
        }
    }

    pub fn indice(self) -> i32 {
        match self {
            Self::Interno => 0,
            Self::Separado => 1,
            Self::Icone => 2,
        }
    }
}

/// Lê o ajustes.txt padrão (vazio se não abrir)
pub fn ler_padrao() -> BTreeMap<String, String> {
    caminho_padrao().and_then(|p| ler(&p).ok()).unwrap_or_default()
}
/// Ajustes > Aparência > Cor de destaque em RGB; None no azul e no multicor (cada lugar fica com o próprio azul).
/// Lida do arquivo no máximo a cada 2 s: os menus pedem a cor a cada quadro
pub fn destaque_rgb() -> Option<(f32, f32, f32)> {
    destaque_cache().1
}
/// (nome do destaque, cor do destaque) lidos no máximo a cada 2 s, com o tema claro/escuro da mesma leitura: os menus
/// pedem a cor a cada quadro, então nem o arquivo nem o registro são lidos aqui fora da janela de 2 s
fn destaque_cache() -> (String, Option<(f32, f32, f32)>) {
    type Cache = Option<(std::time::Instant, String, Option<(f32, f32, f32)>)>;
    static C: std::sync::Mutex<Cache> = std::sync::Mutex::new(None);
    if let Ok(g) = C.lock() {
        if let Some((t, n, v)) = g.as_ref() {
            if t.elapsed().as_secs() < 2 {
                return (n.clone(), *v);
            }
        }
    }
    let escuro = crate::app2d::dark();
    let d = setting("destaque", "azul");
    let v = if d == "azul" { None } else { destaque_hex(&d, escuro) }.map(|c| (((c >> 16) & 255) as f32 / 255.0, ((c >> 8) & 255) as f32 / 255.0, (c & 255) as f32 / 255.0));
    if let Ok(mut g) = C.lock() {
        *g = Some((std::time::Instant::now(), d.clone(), v));
    }
    (d, v)
}
/// as cores de destaque do macOS 15 (o controlAccentColor lido no Sequoia, em sRGB): nome, tema claro, tema escuro. No
/// escuro o vermelho, o roxo e o amarelo ficam mais vivos e o grafite mais escuro; a lavanda não existe no Mac
pub const DESTAQUES: [(&str, u32, u32); 9] = [
    ("azul", 0x007AFF, 0x007AFF),
    ("roxo", 0x953D96, 0xA550A7),
    ("rosa", 0xF74F9E, 0xF74F9E),
    ("vermelho", 0xE0383E, 0xFF5257),
    ("laranja", 0xF7821B, 0xF7821B),
    ("amarelo", 0xFFC726, 0xFFC600),
    ("verde", 0x62BA46, 0x62BA46),
    ("grafite", 0x989898, 0x8C8C8C),
    ("lavanda", 0x98A8D9, 0x98A8D9),
];
/// o fundo da linha escolhida no Sequoia (o item do menu e a barra lateral dos Ajustes do Sistema): o Mac não pinta
/// com a cor de destaque, e sim com um tom mais escuro e mais saturado. Medido no macOS 15, na barra lateral dos Ajustes
/// do Sistema: nome, tema claro, tema escuro (o vermelho bate com o do menu)
pub const SELECOES: [(&str, u32, u32); 8] = [
    ("azul", 0x0064E1, 0x0052D2),
    ("roxo", 0x8D108F, 0xB717B5),
    ("rosa", 0xCE4182, 0xD2347A),
    ("vermelho", 0xC2151A, 0xDA292C),
    ("laranja", 0xD86000, 0xE05F00),
    ("amarelo", 0xD49E00, 0xD69D00),
    ("verde", 0x339815, 0x349C16),
    ("grafite", 0xB6B6B6, 0x787878),
];
/// a cor dos controles cheios do Sequoia (chave ligada, botão de opção, caixa marcada, trilho do controle deslizante): o
/// Mac usa um tom mais fundo que o destaque, em degradê de cima para baixo. Medido na chave dos Ajustes do Sistema do
/// macOS 15: nome, (claro: topo, meio, base), (escuro: topo, meio, base)
pub const CONTROLES: [(&str, [u32; 3], [u32; 3]); 8] = [
    ("azul", [0x027AFC, 0x1284FF, 0x248DFC], [0x145FCE, 0x1664D8, 0x1769E5]),
    ("roxo", [0x9D14A1, 0xA623AA, 0xA932AD], [0xB729B7, 0xC02BC0, 0xCA2DCA]),
    ("rosa", [0xE84B93, 0xEB579C, 0xEA63A2], [0xCE4382, 0xD8478A, 0xE54A90]),
    ("vermelho", [0xD91920, 0xDE282F, 0xDD373E], [0xD6393D, 0xE03D41, 0xED4044]),
    ("laranja", [0xF36C00, 0xF67608, 0xF37E1B], [0xDA6700, 0xE76C00, 0xF27200]),
    ("amarelo", [0xECB100, 0xF2B70A, 0xEFBA1D], [0xD29D03, 0xDCA604, 0xE7AF04]),
    ("verde", [0x3CAB1A, 0x49B329, 0x56B738], [0x439F28, 0x47A82B, 0x4CAF2D]),
    ("grafite", [0x7B7B7B, 0x848484, 0x8A8A8A], [0x959595, 0x959595, 0x959595]),
];
/// os três tons (topo, meio, base) dos controles cheios pelo nome do destaque; a lavanda não existe no Mac
pub fn controle_hex(nome: &str, escuro: bool) -> Option<[u32; 3]> {
    CONTROLES.iter().find(|d| d.0 == nome).map(|d| if escuro { d.2 } else { d.1 })
}
/// o tom da linha escolhida (0xRRGGBB) pelo nome do destaque; a lavanda não existe no Mac e fica sem tom
pub fn selecao_hex(nome: &str, escuro: bool) -> Option<u32> {
    SELECOES.iter().find(|d| d.0 == nome).map(|d| if escuro { d.2 } else { d.1 })
}
/// o fundo do item escolhido nos menus do Sequoia; o azul continua com o tom de sempre dos menus
pub fn destaque_menu_rgb(escuro: bool) -> Option<(f32, f32, f32)> {
    let rgb = |c: u32| (((c >> 16) & 255) as f32 / 255.0, ((c >> 8) & 255) as f32 / 255.0, (c & 255) as f32 / 255.0);
    // destaque_cache guarda a leitura do arquivo (os menus pedem a cor a cada quadro)
    let (nome, v) = destaque_cache();
    v?;
    selecao_hex(&nome, escuro).map(rgb).or(v)
}
/// a cor de destaque do tema: no Golden Gate os tons Claro/Escuro do macOS 27 (crate::accent_rgb), nos outros destaque_hex
pub fn destaque_tema(nome: &str, escuro: bool, golden: bool) -> Option<u32> {
    if golden {
        crate::util::accent_rgb(nome, escuro, true)
    } else {
        destaque_hex(nome, escuro)
    }
}
/// a cor de destaque (0xRRGGBB) pelo nome do ajuste "destaque", no tema claro ou escuro
pub fn destaque_hex(nome: &str, escuro: bool) -> Option<u32> {
    // os valores medidos valem só no Sequoia; os outros temas ficam com as cores de antes
    if !crate::tema::sequoia() || crate::tema::system1() {
        return DESTAQUES_ANTIGOS.iter().find(|d| d.0 == nome).map(|d| d.1);
    }
    DESTAQUES.iter().find(|d| d.0 == nome).map(|d| if escuro { d.2 } else { d.1 })
}
/// as cores de destaque de antes (uma só para o claro e o escuro), dos temas que não são o Sequoia
const DESTAQUES_ANTIGOS: [(&str, u32); 9] = [
    ("azul", 0x007AFF),
    ("roxo", 0x953D96),
    ("rosa", 0xF74F9E),
    ("vermelho", 0xE0383E),
    ("laranja", 0xF7821B),
    ("amarelo", 0xFCB827),
    ("verde", 0x62BA46),
    ("grafite", 0x8C8C8C),
    ("lavanda", 0x98A8D9),
];
/// shell::Setting(chave, padrão) lendo o arquivo na hora
pub fn setting(chave: &str, padrao: &str) -> String {
    ler_padrao().get(chave).cloned().unwrap_or_else(|| padrao.to_string())
}
