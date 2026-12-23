//! Folha "Propriedades" do Windows (de um arquivo ou pasta) trocada pelo "Obter Informações" do Finder, por fora:
//! qualquer programa que peça as propriedades de um arquivo (SHObjectProperties, o verbo "properties", Alt+Enter)
//! recebe a janela do Mac. `propriedades_mac=0` desliga; ligada por padrão; fica de fora no Leopard.
//! A folha fica no lugar enquanto lemos a página Geral e esperamos a janela do Finder.
//! Só fechamos a folha depois que o processo iniciado para esse pedido exibir Obter Informações.
use std::collections::HashMap;
use std::sync::Mutex;

use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

use crate::{liquid, log, shell};

// O gancho de diálogos e a thread que resolve a folha podem receber o SHOW em qualquer ordem.
// Só a thread da interface retira o véu; a thread de leitura publica o resultado aqui.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Fase {
    Lendo,
    Fechando,
    Nativa,
}
type Folhas = HashMap<(isize, u32), Fase>;
static VISTAS: Mutex<Option<Folhas>> = Mutex::new(None);

fn fase(h: HWND, tid: u32) -> Option<Fase> {
    VISTAS.lock().unwrap().as_ref()?.get(&(h.0 as isize, tid)).copied()
}
fn manter(fase: Option<Fase>, ms: u32) -> bool {
    match fase {
        None => ms < 700, // ainda na fila da Executar
        Some(Fase::Lendo | Fase::Fechando) => ms < 2500,
        Some(Fase::Nativa) => false,
    }
}
pub fn aguarda_info(h: HWND, tid: u32, ms: u32) -> bool {
    let mut g = VISTAS.lock().unwrap();
    let v = g.get_or_insert_with(HashMap::new);
    let chave = (h.0 as isize, tid);
    if manter(v.get(&chave).copied(), ms) {
        return true;
    }
    // A leitura pode estar bloqueada (por exemplo, uma pasta de rede). Depois do prazo
    // não abra o Finder nem feche a folha devolvida ao usuário.
    v.insert(chave, Fase::Nativa);
    false
}

pub fn ligado() -> bool {
    shell::setting("propriedades_mac", "1") == "1" && !liquid::leopard()
}
/// o texto de uma janela de outro processo: GetWindowText só lê o título; campos precisam do WM_GETTEXT (com prazo)
fn texto(h: HWND) -> String {
    unsafe {
        let mut n = 0usize;
        if SendMessageTimeoutW(h, WM_GETTEXTLENGTH, WPARAM(0), LPARAM(0), SMTO_ABORTIFHUNG, 300, Some(&mut n)).0 == 0 || n == 0 || n > 4096 {
            return String::new();
        }
        let mut buf = vec![0u16; n + 1];
        let mut lidos = 0usize;
        if SendMessageTimeoutW(h, WM_GETTEXT, WPARAM(n + 1), LPARAM(buf.as_mut_ptr() as isize), SMTO_ABORTIFHUNG, 300, Some(&mut lidos)).0 == 0 {
            return String::new();
        }
        buf.truncate(lidos.min(n));
        String::from_utf16_lossy(&buf)
    }
}
pub fn titulo_de_propriedades(t: &str) -> bool {
    let l = t.to_lowercase();
    if (l.ends_with(" properties") && t.len() > 11) || (l.ends_with(" propriedades") && t.len() > 13) || l.starts_with("propriedades de ") {
        return true;
    }
    // ligada por padrão agora: o título da folha nos outros idiomas do Windows (antes só inglês e português, e a
    // folha do Windows ficava na tela nos outros)
    const ANTES: [&str; 6] = ["propiedades de ", "propriétés de ", "eigenschaften von ", "proprietà - ", "właściwości: ", "свойства: "];
    const DEPOIS: [&str; 3] = [" eigenschaften", " özellikleri", " のプロパティ"];
    ANTES.iter().any(|p| l.starts_with(p) && l.len() > p.len()) || DEPOIS.iter().any(|s| l.ends_with(s) && l.len() > s.len())
}
fn tem_abas(h: HWND) -> bool {
    unsafe { FindWindowExW(h, None, w!("SysTabControl32"), PCWSTR::null()).map(|c| !c.0.is_null()).unwrap_or(false) }
}
// Controles da página Geral do shell32. Os rótulos, a direção do texto e o título variam com o idioma.
// Na página Atalho os mesmos IDs de tipo e local descrevem o DESTINO, não o arquivo .lnk.
const ID_NOME: i32 = 13156;
const ID_TIPO: i32 = 13059;
const ID_LOCAL: i32 = 13065;
const ID_NOME_ATALHO: i32 = 102;
const ID_DESTINO: i32 = 13058;

fn campo(pagina: HWND, id: i32) -> Option<HWND> {
    let c = unsafe { GetDlgItem(pagina, id) }.ok()?;
    let classe = shell::class_name(c);
    (classe.eq_ignore_ascii_case("Edit") || classe.eq_ignore_ascii_case("Static")).then_some(c)
}
enum Pagina {
    Geral(HWND, HWND, HWND),
    Atalho,
}
/// No SHOW só inspecionamos a estrutura. Texto, disco e criação de processo ficam na thread.
pub fn candidata(h: HWND) -> bool {
    tem_abas(h) && ligado() && pagina(h).is_some()
}
fn pagina(h: HWND) -> Option<Pagina> {
    unsafe {
        let mut p = HWND::default();
        while let Ok(filha) = FindWindowExW(h, p, w!("#32770"), PCWSTR::null()) {
            p = filha;
            if IsWindowVisible(h).as_bool() && !IsWindowVisible(p).as_bool() {
                continue;
            }
            if let (Some(local), Some(tipo)) = (campo(p, ID_LOCAL), campo(p, ID_TIPO)) {
                if let Some(nome) = campo(p, ID_NOME) {
                    return Some(Pagina::Geral(nome, local, tipo));
                }
                if campo(p, ID_NOME_ATALHO).is_some() && campo(p, ID_DESTINO).is_some() {
                    return Some(Pagina::Atalho);
                }
            }
        }
    }
    None
}
unsafe extern "system" fn junta(c: HWND, l: LPARAM) -> BOOL {
    if IsWindowVisible(c).as_bool() && (GetDlgCtrlID(c) == ID_LOCAL || shell::class_name(c).eq_ignore_ascii_case("Static")) {
        (*(l.0 as *mut Vec<HWND>)).push(c);
    }
    TRUE
}
#[derive(Default, Debug)]
struct Lido {
    local: String,
    nome: String,
    tipo: String,
    /// folha de uma unidade: a letra do "Drive C:" / "Unidade C:" ao lado do gráfico de pizza
    unidade: Option<char>,
    /// folha de vários itens ("3 Files, 1 Folder" / "3 arquivos, 1 pasta"): quantos
    varios: usize,
}
/// "3 Files, 1 Folder", "2 arquivos, 1 pasta", "5 Elemente"...: a soma dos números (0 se não for um texto assim)
pub fn quantos_itens(t: &str) -> usize {
    let l = t.to_lowercase();
    let palavras = ["file", "folder", "item", "arquivo", "pasta", "archivo", "carpeta", "fichier", "dossier", "datei", "ordner", "element", "elemento", "cartella"];
    if !palavras.iter().any(|p| l.contains(p)) || l.contains('\\') {
        return 0;
    }
    l.split(|c: char| !c.is_ascii_digit()).filter_map(|n| n.parse::<usize>().ok()).sum()
}
/// "All in C:\x" / "Tudo em C:\x" / "Alle in C:\x": a pasta
pub fn pasta_de_todos(t: &str) -> Option<String> {
    let i = t.find(":\\").or_else(|| t.find("\\\\"))?;
    let ini = if t[..i].ends_with(|c: char| c.is_ascii_alphabetic()) && t[..i].chars().count() >= 1 { i - 1 } else { i };
    let p = t[ini..].trim().to_string();
    (ini > 0).then_some(p)
}
/// "Drive C:", "Unidade C:", "Laufwerk C:"… (o rótulo da pizza da folha de uma unidade): a letra, sem depender do idioma
pub fn letra_de_unidade(t: &str) -> Option<char> {
    let t = t.trim();
    let c: Vec<char> = t.chars().collect();
    let n = c.len();
    (n >= 4 && n <= 24 && c[n - 1] == ':' && c[n - 2].is_ascii_alphabetic() && c[n - 3] == ' ').then(|| c[n - 2].to_ascii_uppercase())
}
// Volumes e seleções têm outro modelo de página, sem o campo de nome de um item.
fn ler_especial(h: HWND) -> Lido {
    let mut todas: Vec<HWND> = Vec::new();
    unsafe {
        let _ = EnumChildWindows(h, Some(junta), LPARAM(&mut todas as *mut _ as isize));
    }
    let mut b = Lido::default();
    for c in todas {
        let t = texto(c);
        if unsafe { GetDlgCtrlID(c) } == ID_LOCAL {
            b.local = t;
        } else if let Some(unidade) = letra_de_unidade(&t) {
            b.unidade = Some(unidade);
        } else if b.varios == 0 {
            b.varios = quantos_itens(&t);
        }
    }
    b
}
/// o caminho do item da folha: pasta + nome; com a extensão escondida, a do tipo ("Application (.exe)")
pub fn caminho_de(local: &str, nome: &str, tipo: &str, existe: impl Fn(&str) -> bool) -> Option<String> {
    if nome.is_empty() && local.len() == 3 && local.as_bytes()[0].is_ascii_alphabetic() && local.ends_with(":\\") && existe(local) {
        return Some(local[..2].to_string()); // a unidade ("C:"), como o Finder a reconhece
    }
    if !std::path::Path::new(local).is_absolute() || local.starts_with(r"\\.\") || local.starts_with(r"\\?\")
        || local.contains(['"', '|']) || nome.is_empty() || matches!(nome, "." | "..") || nome.contains(['\\', '/', ':', '"', '|']) {
        return None;
    }
    let c = format!("{}\\{}", local.trim_end_matches('\\'), nome);
    if let Some((_, resto)) = tipo.rsplit_once("(.") {
        if let Some((ext, _)) = resto.split_once(')') {
            if !ext.is_empty() && !ext.contains(['\\', '/', ':', '"', '|', '*', '?']) {
                let sufixo = format!(".{ext}");
                let com = format!("{c}{sufixo}");
                if !nome.to_lowercase().ends_with(&sufixo.to_lowercase()) {
                    return existe(&com).then_some(com);
                }
                if !existe(&c) {
                    return existe(&com).then_some(com);
                }
            }
        }
    }
    existe(&c).then_some(c)
}

// A abertura é assíncrona: iniciar o processo não garante que ele conseguiu criar a janela.
// Uma janela de outra instância do Finder não confirma este pedido.
fn info_visivel(pid: u32) -> Option<HWND> {
    unsafe {
        let mut h = HWND::default();
        while let Ok(info) = FindWindowExW(None, h, w!("ArquivosInfo"), PCWSTR::null()) {
            h = info;
            let mut dono = 0;
            GetWindowThreadProcessId(h, Some(&mut dono));
            if dono == pid && IsWindowVisible(h).as_bool() {
                return Some(h);
            }
        }
    }
    None
}
// Só reutilize fichas de um único item iniciadas por este Shell. O título pode
// ser igual para duas pastas diferentes. Não há ponteiros nem handles de processo aqui.
static FICHAS: Mutex<Vec<(String, u32, isize)>> = Mutex::new(Vec::new());

fn ficha_aberta(fichas: &mut Vec<(String, u32, isize)>, caminho: &str, viva: impl Fn(u32, isize) -> bool) -> Option<isize> {
    fichas.retain(|&(_, pid, hwnd)| viva(pid, hwnd));
    fichas.iter().find(|(p, _, _)| p == caminho).map(|f| f.2)
}
fn reativar(caminho: &str) -> bool {
    let aberta = ficha_aberta(&mut FICHAS.lock().unwrap(), caminho, |pid, hwnd| unsafe {
        let w = HWND(hwnd as *mut _);
        let mut dono = 0;
        GetWindowThreadProcessId(w, Some(&mut dono));
        dono == pid && IsWindowVisible(w).as_bool() && shell::class_name(w) == "ArquivosInfo"
    });
    let Some(hwnd) = aberta else { return false };
    let w = HWND(hwnd as *mut _);
    unsafe {
        if IsIconic(w).as_bool() {
            let _ = ShowWindowAsync(w, SW_RESTORE);
        }
        let _ = SetForegroundWindow(w);
        IsWindowVisible(w).as_bool()
    }
}
fn mesma_folha(h: HWND, tid: u32) -> bool {
    unsafe { tid != 0 && GetWindowThreadProcessId(h, None) == tid && IsWindowVisible(h).as_bool() && tem_abas(h) }
}
// A folha continua utilizável enquanto o Finder inicia. Não descarte alterações feitas nesse intervalo.
fn pode_trocar(h: HWND, tid: u32) -> bool {
    const ID_APPLY_NOW: i32 = 0x3021;
    fase(h, tid) == Some(Fase::Lendo) && mesma_folha(h, tid) && unsafe {
        IsWindowEnabled(h).as_bool() && !GetDlgItem(h, ID_APPLY_NOW).is_ok_and(|c| IsWindowEnabled(c).as_bool())
    }
}
fn mostrar_info(h: HWND, tid: u32, onde: RECT, opcao: &str, alvo: &str) -> bool {
    if !pode_trocar(h, tid) || !ligado() || shell::foto() {
        return false;
    }
    let unico = opcao == "--info-arquivo";
    if unico && reativar(alvo) {
        log!("propriedades: ficha já aberta");
        return pode_trocar(h, tid) && unsafe { PostMessageW(h, WM_CLOSE, WPARAM(0), LPARAM(0)).is_ok() };
    }
    let dir = shell::dir();
    let finder = std::path::Path::new(&dir).join(nomes::EXE_FINDER);
    let Ok(mut filho) = std::process::Command::new(finder).current_dir(dir)
        .arg(opcao).arg(alvo).arg(onde.left.to_string()).arg(onde.top.to_string()).spawn() else {
        log!("propriedades: não iniciou o Finder, fica a do Windows");
        return false;
    };
    for _ in 0..100 {
        if !mesma_folha(h, tid) || fase(h, tid) != Some(Fase::Lendo) {
            return false;
        }
        if let Some(info) = info_visivel(filho.id()) {
            if !pode_trocar(h, tid) {
                return false;
            }
            if unico {
                let mut fichas = FICHAS.lock().unwrap();
                if fichas.len() >= 64 {
                    fichas.remove(0);
                }
                fichas.push((alvo.to_owned(), filho.id(), info.0 as isize));
            }
            let fechando = unsafe { PostMessageW(h, WM_CLOSE, WPARAM(0), LPARAM(0)).is_ok() };
            log!("propriedades: Obter Informações visível (pid {})", filho.id());
            return fechando;
        }
        if !matches!(filho.try_wait(), Ok(None)) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    log!("propriedades: sem janela do Finder, fica a do Windows");
    false
}
fn trocar(hw: HWND, tid: u32, onde: RECT) -> bool {
    let mut b = Lido::default();
    let mut pediu_geral = false;
    let mut pronto = false;
    for _ in 0..25 {
        if !mesma_folha(hw, tid) || fase(hw, tid) != Some(Fase::Lendo) {
            return false;
        }
        match pagina(hw) {
            Some(Pagina::Geral(nome, local, tipo)) => {
                b = Lido { nome: texto(nome), local: texto(local), tipo: texto(tipo), ..Default::default() };
                if !b.local.is_empty() && !b.nome.is_empty() && !b.tipo.is_empty() {
                    pronto = true;
                    break;
                }
            }
            Some(Pagina::Atalho) => {
                if !pediu_geral {
                    // Só o modelo de atalho precisa materializar a página Geral (PSM_SETCURSEL).
                    unsafe { let _ = PostMessageW(hw, WM_USER + 101, WPARAM(0), LPARAM(0)); }
                    pediu_geral = true;
                }
            }
            None if !pediu_geral => {
                b = ler_especial(hw);
                if (b.unidade.is_some() && b.local.is_empty()) || (b.varios > 1 && !b.local.is_empty()) {
                    pronto = true;
                    break;
                }
            }
            None => {}
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    if !pronto {
        log!("propriedades: página incompleta, fica a do Windows");
        return false;
    }
    if let Some(l) = b.unidade.filter(|_| b.local.is_empty()) {
        // uma unidade: o Obter Informações do volume
        b.local = format!("{l}:\\");
        b.nome.clear();
    }
    let existe = |p: &str| std::path::Path::new(p).exists();
    if b.varios > 1 {
        // vários itens: um Obter Informações por item, como o Cmd+I do Finder (a seleção vem do Explorador de onde veio)
        let pasta = pasta_de_todos(&b.local);
        use comum::windows::Win32::System::Com::*;
        let Ok(()) = (unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok() }) else { return false };
        let sel = crate::semwin::selecao_provavel(|e| e.sel.len() == b.varios && pasta.as_ref().map_or(true, |p| e.sel.iter().all(|x| x.to_lowercase().starts_with(&p.to_lowercase()))));
        unsafe { CoUninitialize() };
        if let Some(e) = sel {
            let lista: Vec<String> = e.sel.into_iter().take(10).collect();
            return mostrar_info(hw, tid, onde, "--info-arquivos", &lista.join("|"));
        }
        return false;
    }
    let Some(caminho) = caminho_de(&b.local, &b.nome, &b.tipo, existe) else {
        log!("propriedades: sem caminho, fica a do Windows");
        return false;
    };
    mostrar_info(hw, tid, onde, "--info-arquivo", &caminho)
}
/// o caminho para o --info-arquivo, se o item existe no disco (a raiz vai sem a barra, que escaparia a aspa)
fn caminho_direto(caminho: &str, existe: impl Fn(&str) -> bool) -> Option<String> {
    (!caminho.is_empty() && existe(caminho)).then(|| caminho.trim_end_matches('\\').to_string())
}
/// issue #151: as propriedades pedidas pela própria mesa. A folha nasceria neste processo, que o gancho ignora
/// (WINEVENT_SKIPOWNPROCESS), e a do Windows ficava na tela: abre direto o Obter Informações do Finder
pub fn direto(caminho: &str) -> bool {
    if !ligado() {
        return false;
    }
    let finder = format!("{}\\{}", shell::dir(), nomes::EXE_FINDER);
    let existe = |p: &str| std::path::Path::new(p).exists();
    let Some(c) = caminho_direto(caminho, existe).filter(|_| existe(&finder)) else { return false };
    shell::abrir(Some("open"), &finder, &format!("--info-arquivo \"{c}\""), "", SW_SHOWNORMAL);
    true
}
fn pegar(h: HWND, tid: u32) {
    let chave = (h.0 as isize, tid);
    {
        let mut g = VISTAS.lock().unwrap();
        let v = g.get_or_insert_with(HashMap::new);
        if v.len() > 64 {
            v.retain(|_, fase| *fase == Fase::Lendo);
        }
        if v.contains_key(&chave) {
            return;
        }
        v.insert(chave, Fase::Lendo);
    }
    let mut r = RECT::default();
    let fechando = unsafe { GetWindowRect(h, &mut r).is_ok() } && trocar(h, tid, r);
    if let Some(fase) = VISTAS.lock().unwrap().as_mut().and_then(|v| v.get_mut(&chave)) {
        if *fase == Fase::Lendo {
            *fase = if fechando { Fase::Fechando } else { Fase::Nativa };
        }
    }
}
/// As abas e os controles podem chegar depois do SHOW. O título só é necessário para
/// os modelos antigos (volume ou seleção), nunca para identificar um arquivo ou pasta.
pub fn olhar(h: HWND) {
    if !ligado() {
        return;
    }
    let tid = unsafe { GetWindowThreadProcessId(h, None) };
    let hh = h.0 as isize;
    std::thread::spawn(move || {
        let h = HWND(hh as *mut _);
        for _ in 0..25 {
            if tid == 0 || unsafe { GetWindowThreadProcessId(h, None) } != tid {
                return;
            }
            if mesma_folha(h, tid) && shell::class_name(h) == "#32770" && (pagina(h).is_some() || titulo_de_propriedades(&texto(h))) {
                pegar(h, tid);
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    });
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn veu_ate_fechar_ou_devolver() {
        assert!(manter(None, 0));
        assert!(!manter(None, 700));
        assert!(manter(Some(Fase::Lendo), 900));
        assert!(manter(Some(Fase::Fechando), 1100));
        assert!(!manter(Some(Fase::Nativa), 15));
        assert!(!manter(Some(Fase::Fechando), 2500));
    }
    #[test]
    fn leitura_atrasada_nao_fecha_a_folha_devolvida() {
        let h = HWND::default();
        let chave = (0, 7);
        VISTAS.lock().unwrap().get_or_insert_with(HashMap::new).insert(chave, Fase::Lendo);
        assert!(aguarda_info(h, 7, 2499));
        assert!(!aguarda_info(h, 7, 2500));
        assert_eq!(fase(h, 7), Some(Fase::Nativa));
        assert!(!aguarda_info(h, 7, 10));
        VISTAS.lock().unwrap().as_mut().unwrap().remove(&chave);
    }
    #[test]
    fn ficha_se_distingue_por_caminho_e_dono() {
        let mut fichas = vec![(r"C:\A\Menu.txt".into(), 1, 11), (r"C:\B\Menu.txt".into(), 2, 22)];
        assert_eq!(ficha_aberta(&mut fichas, r"C:\B\Menu.txt", |_, _| true), Some(22));
        assert_eq!(ficha_aberta(&mut fichas, r"C:\C\Menu.txt", |_, _| true), None);
        assert_eq!(ficha_aberta(&mut fichas, r"C:\A\Menu.txt", |pid, h| pid == 2 && h == 22), None);
        assert_eq!(fichas.len(), 1);
    }
    #[test]
    fn unidades() {
        assert_eq!(letra_de_unidade("Drive C:"), Some('C'));
        assert_eq!(letra_de_unidade("Unidade d:"), Some('D'));
        assert_eq!(letra_de_unidade("Location:"), None);
        assert_eq!(letra_de_unidade("C:"), None);
        let existe = |p: &str| p == "C:\\";
        assert_eq!(caminho_de("C:\\", "", "", existe), Some("C:".into()));
    }
    #[test]
    fn caminho_pedido_pela_mesa() {
        let existe = |p: &str| p == "D:\\" || p == "C:\\Users\\x\\Desktop";
        assert_eq!(caminho_direto("D:\\", existe), Some("D:".into()));
        assert_eq!(caminho_direto("C:\\Users\\x\\Desktop", existe), Some("C:\\Users\\x\\Desktop".into()));
        assert_eq!(caminho_direto("::{645FF040-5081-101B-9F08-00AA002F954E}", existe), None);
        assert_eq!(caminho_direto("", existe), None);
    }
    #[test]
    fn titulos() {
        assert!(titulo_de_propriedades("notas.txt Properties"));
        assert!(titulo_de_propriedades("Propriedades de notas.txt"));
        assert!(titulo_de_propriedades("notas.txt Propriedades"));
        assert!(!titulo_de_propriedades("Properties"));
        assert!(!titulo_de_propriedades("Run"));
        assert!(titulo_de_propriedades("Propiedades de notas.txt"));
        assert!(titulo_de_propriedades("Propriétés de notas.txt"));
        assert!(titulo_de_propriedades("Eigenschaften von notas.txt"));
        assert!(!titulo_de_propriedades("Eigenschaften von "));
    }
    #[test]
    fn caminho_com_extensao_escondida() {
        let existe = |p: &str| p == "C:\\Windows\\notepad.exe" || p == "C:\\Users\\x\\a.txt";
        assert_eq!(caminho_de("C:\\Windows", "notepad", "Application (.exe)", existe), Some("C:\\Windows\\notepad.exe".into()));
        assert_eq!(caminho_de("C:\\Users\\x\\", "a.txt", "Text Document (.txt)", existe), Some("C:\\Users\\x\\a.txt".into()));
        assert_eq!(caminho_de("", "a.txt", "", existe), None);
        assert_eq!(caminho_de("C:\\", "nada", "", existe), None);
    }
    #[test]
    fn caminho_independe_do_idioma() {
        let pasta = r"E:\Загрузка тест";
        for tipo in ["Текстовый документ (.txt)", "Text Document (.txt)", "文書 (.txt)", "مستند (.txt)"] {
            let path = r"E:\Загрузка тест\План 2.txt";
            assert_eq!(caminho_de(pasta, "План 2", tipo, |p| p == path), Some(path.into()));
            assert_eq!(caminho_de(pasta, "План 2.txt", tipo, |p| p == path), Some(path.into()));
        }
        assert_eq!(caminho_de(pasta, "Фото", "Папка с файлами", |_| true), Some(r"E:\Загрузка тест\Фото".into()));
        assert_eq!(caminho_de(r"\\servidor\pasta", "a.txt", "", |_| true), Some(r"\\servidor\pasta\a.txt".into()));
    }
    #[test]
    fn atalho_nao_abre_alvo_nem_homonimo() {
        let existe = |p: &str| p == r"C:\test\editor" || p == r"C:\test\editor.lnk";
        assert_eq!(caminho_de(r"C:\test", "editor", "Ярлык (.lnk)", existe), Some(r"C:\test\editor.lnk".into()));
        assert_eq!(caminho_de("Windows", "editor", "", existe), None);
        assert_eq!(caminho_de(r"C:\test", "editor", "Ярлык (.lnk)", |p| p == r"C:\test\editor"), None);
    }
    #[test]
    fn extensao_repetida() {
        let path = r"C:\tmp\a.txt.txt";
        assert_eq!(caminho_de(r"C:\tmp", "a.txt", "Text (.txt)", |p| p == path), Some(path.into()));
    }
    #[test]
    fn rejeita_caminhos_incompletos() {
        for pasta in ["", "C:", r"..\pasta", r"\\.\com1", r"\\?\C:\temp"] {
            assert_eq!(caminho_de(pasta, "file", "", |_| true), None);
        }
        for nome in ["", ".", "..", r"..\private", "a/b", "f:stream", "a|b", "a\"b"] {
            assert_eq!(caminho_de(r"C:\test", nome, "", |_| true), None);
        }
        assert_eq!(caminho_de(r"C:\test", "a", r"(.txt\foo)", |p| p.ends_with("foo")), None);
    }
    #[test]
    fn varios_itens() {
        assert_eq!(quantos_itens("3 Files, 1 Folder"), 4);
        assert_eq!(quantos_itens("2 arquivos, 1 pasta"), 3);
        assert_eq!(quantos_itens("Drive C:"), 0);
        assert_eq!(pasta_de_todos("All in C:\\Users\\x\\Desktop"), Some("C:\\Users\\x\\Desktop".into()));
        assert_eq!(pasta_de_todos("Tudo em D:\\"), Some("D:\\".into()));
    }
}
