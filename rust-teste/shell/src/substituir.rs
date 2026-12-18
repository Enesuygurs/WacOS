//! Substituições de Texto do macOS (Ajustes do Sistema > Teclado > Substituições de Texto): com `text_replacement=1`,
//! digitar um atalho ("omw") seguido de espaço, pontuação, Enter ou Tab em qualquer app troca pelo texto ("On my way!").
//!
//! O gancho do teclado (principal::key_hook) chama `tecla` a cada tecla física: ele só anota a palavra atual na memória e,
//! quando ela é um atalho, engole o separador e acorda a thread que digita. Essa thread manda numa chamada só de SendInput
//! os apagares, o texto, o separador engolido e as teclas apertadas nesse meio-tempo, nessa ordem: o app nunca vê o
//! separador antes da troca.
//!
//! Privacidade: o que é digitado nunca vai para o log nem para o disco; a palavra some a cada espaço, clique ou troca de
//! foco, e nada é anotado em campos de senha do Windows. Janela de administrador: o Windows não mostra as teclas dela a um
//! Shell sem elevação, então ali nada acontece.
use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender};
use std::sync::{Mutex, OnceLock, RwLock};

use comum::substituicoes::{self, Item};
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::System::SystemInformation::GetTickCount;
use comum::windows::Win32::UI::Input::KeyboardAndMouse::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;

use crate::{jogo, shell};

static LIGADO: AtomicBool = AtomicBool::new(false);
/// os atalhos em minúsculas, letra a letra
static LISTA: RwLock<Vec<(Vec<char>, String)>> = RwLock::new(Vec::new());
static CLIQUE: AtomicBool = AtomicBool::new(false);

pub fn ligado() -> bool {
    LIGADO.load(Ordering::Relaxed)
}
/// dos ganchos do mouse: um clique pode ter mudado o cursor de texto de lugar
pub fn clique() {
    CLIQUE.store(true, Ordering::Relaxed);
}

// ---------------------------------------------------------------------------
// a palavra que está sendo digitada (sem Windows aqui: é o que os testes conferem)
const MAX_PALAVRA: usize = 64;

#[derive(Default)]
struct Digitado {
    palavra: Vec<char>,
    /// o que vem antes do cursor é desconhecido (tecla morta, apagou além do que foi visto): espera o próximo separador
    cega: bool,
}
#[derive(PartialEq)]
#[cfg_attr(test, derive(Debug))]
struct Troca {
    apagar: usize,
    texto: String,
}
fn minuscula(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}
/// faz parte da palavra: não separa ("rock'n'roll", "nome_do_arquivo")
fn de_palavra(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '\'' | '\u{2019}')
}
fn lista_de(itens: Vec<Item>) -> Vec<(Vec<char>, String)> {
    itens.into_iter().map(|i| (i.atalho.chars().map(minuscula).collect(), i.texto)).collect()
}
impl Digitado {
    fn zera(&mut self) {
        self.palavra.clear();
        self.cega = false;
    }
    fn perde(&mut self) {
        self.palavra.clear();
        self.cega = true;
    }
    fn apaga(&mut self) {
        if self.palavra.pop().is_none() {
            self.cega = true;
        }
    }
    /// uma letra, ou um separador que pode fechar um atalho
    fn digita(&mut self, c: char, lista: &[(Vec<char>, String)]) -> Option<Troca> {
        let t = if de_palavra(c) { None } else { self.procura(c, lista) };
        if t.is_some() || c.is_whitespace() {
            self.zera();
            return t;
        }
        if !de_palavra(c) && self.cega {
            self.zera(); // a pontuação separa: daqui para a frente sabe-se o que há antes do cursor
        }
        if !self.cega {
            self.palavra.push(c);
            if self.palavra.len() > MAX_PALAVRA {
                self.perde();
            }
        }
        None
    }
    /// o atalho mais comprido que termina no cursor e começa no começo de uma palavra
    fn procura(&self, sep: char, lista: &[(Vec<char>, String)]) -> Option<Troca> {
        if self.cega || self.palavra.is_empty() {
            return None;
        }
        let p: Vec<char> = self.palavra.iter().map(|c| minuscula(*c)).collect();
        let vale = |a: &[char]| {
            p.ends_with(a) && {
                let i = p.len() - a.len();
                i == 0 || !de_palavra(p[i - 1]) || !de_palavra(a[0])
            }
        };
        let (a, texto) = lista.iter().filter(|(a, _)| !a.is_empty() && vale(a)).max_by_key(|(a, _)| a.len())?;
        // ":-" com ":-)" também na lista: o separador ainda pode ser parte do atalho maior
        if !sep.is_whitespace() {
            let maior: Vec<char> = p.iter().copied().chain([minuscula(sep)]).collect();
            if lista.iter().any(|(b, _)| b.len() > a.len() && (1..=maior.len()).any(|n| n > a.len() && b.starts_with(&maior[maior.len() - n..]))) {
                return None;
            }
        }
        // "Btw" no começo da frase: "By the way" (o atalho da lista em minúsculas)
        let digitada = self.palavra[self.palavra.len() - a.len()];
        let mut texto = texto.clone();
        if digitada.is_uppercase() {
            if let Some(c) = texto.chars().next() {
                texto = c.to_uppercase().chain(texto.chars().skip(1)).collect();
            }
        }
        Some(Troca { apagar: a.len(), texto })
    }
}

// ---------------------------------------------------------------------------
// o que é digitado no lugar
#[derive(Clone, Copy, PartialEq, Debug)]
struct Toque {
    vk: u16,
    scan: u16,
    flags: u32,
}
fn da_tecla(vk: u16, scan: u16, ext: bool, solta: bool) -> Toque {
    Toque { vk, scan, flags: if ext { KEYEVENTF_EXTENDEDKEY.0 } else { 0 } | if solta { KEYEVENTF_KEYUP.0 } else { 0 } }
}
/// o texto inteiro por KEYEVENTF_UNICODE, em UTF-16 (os pares substitutos e as sequências com ZWJ vão juntos)
fn do_texto(t: &str) -> Vec<Toque> {
    t.encode_utf16()
        .flat_map(|u| [0, KEYEVENTF_KEYUP.0].map(|s| Toque { vk: 0, scan: u, flags: KEYEVENTF_UNICODE.0 | s }))
        .collect()
}
/// o separador engolido volta como a própria tecla (Enter, Tab, espaço) ou como o caractere: "!" reenviado como a tecla 1
/// sairia "1" se o Shift já tivesse subido
#[derive(Clone, Copy, PartialEq, Debug)]
enum Separador {
    Tecla { vk: u16, scan: u16, ext: bool },
    Letra(char),
}
fn apagares(n: usize) -> Vec<Toque> {
    (0..n).flat_map(|_| [false, true].map(|s| da_tecla(VK_BACK.0, 0x0E, false, s))).collect()
}
fn toques(apagar: usize, texto: &str, sep: Separador) -> Vec<Toque> {
    let mut v = apagares(apagar);
    v.extend(do_texto(texto));
    match sep {
        Separador::Tecla { vk, scan, ext } => v.extend([false, true].map(|s| da_tecla(vk, scan, ext, s))),
        Separador::Letra(c) => v.extend(do_texto(&c.to_string())),
    }
    v
}
/// tudo numa chamada só: o Windows não deixa outra tecla entrar no meio
fn manda(v: &[Toque]) {
    let e: Vec<INPUT> = v
        .iter()
        .map(|t| INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VIRTUAL_KEY(t.vk), wScan: t.scan, dwFlags: KEYBD_EVENT_FLAGS(t.flags), dwExtraInfo: shell::KEY_MARK, time: 0 } } })
        .collect();
    if !e.is_empty() {
        unsafe { SendInput(&e, std::mem::size_of::<INPUT>() as i32) };
    }
}
/// digita um texto no app da frente (o painel de emojis também usa). Espera o app: fora da thread da interface
pub fn digita_texto(t: &str) {
    if !caixa_moderna().is_some_and(|c| escreve_direto(c, t)) {
        manda(&do_texto(t));
    }
}

/// a caixa de texto do Bloco de Notas novo (e dos apps com a mesma): ela lê tarde os caracteres do KEYEVENTF_UNICODE, e
/// numa rajada uns saem trocados pelos seguintes (medido: 1 em 5). Nela o texto entra de uma vez, pelo EM_REPLACESEL
const CAIXA_MODERNA: &str = "RichEditD2DPT";
const EM_GETSEL: u32 = 0xB0;
const EM_REPLACESEL: u32 = 0xC2;
fn caixa_moderna() -> Option<HWND> {
    const ES_READONLY: i32 = 0x800;
    let mut g = GUITHREADINFO { cbSize: std::mem::size_of::<GUITHREADINFO>() as u32, ..Default::default() };
    unsafe {
        GetGUIThreadInfo(0, &mut g).ok()?;
        let h = g.hwndFocus;
        (!h.0.is_null() && shell::class_name(h) == CAIXA_MODERNA && GetWindowLongW(h, GWL_STYLE) & ES_READONLY == 0).then_some(h)
    }
}
/// false = a janela não aceitou (as teclas ainda servem). Demorou: o texto já está na fila dela e entra depois; repetir
/// pelas teclas o escreveria duas vezes
fn escreve_direto(caixa: HWND, t: &str) -> bool {
    let t: Vec<u16> = t.encode_utf16().chain([0]).collect();
    unsafe { SendMessageTimeoutW(caixa, EM_REPLACESEL, WPARAM(1), LPARAM(t.as_ptr() as isize), SMTO_ABORTIFHUNG, 1000, None).0 != 0 || GetLastError() == ERROR_TIMEOUT }
}
/// onde começa a seleção (o cursor)
fn cursor(caixa: HWND) -> Option<u32> {
    let (mut ini, mut fim) = (0u32, 0u32);
    let ok = unsafe { SendMessageTimeoutW(caixa, EM_GETSEL, WPARAM(&mut ini as *mut u32 as usize), LPARAM(&mut fim as *mut u32 as isize), SMTO_ABORTIFHUNG, 200, None) };
    (ok.0 != 0).then_some(ini)
}
/// espera os apagares chegarem: o cursor recuou e parou
fn espera_apagar(caixa: HWND, antes: u32) {
    let (mut ultimo, mut parado) = (antes, 0);
    for _ in 0..40 {
        std::thread::sleep(std::time::Duration::from_millis(10));
        let Some(c) = cursor(caixa) else { return };
        parado = if c == ultimo && c < antes { parado + 1 } else { 0 };
        if parado == 3 {
            return;
        }
        ultimo = c;
    }
}
/// apaga o atalho, escreve o texto e devolve o separador
fn troca_no_app(p: &Pedido) {
    if let Some((caixa, antes)) = caixa_moderna().and_then(|c| Some((c, cursor(c)?))) {
        manda(&apagares(p.troca.apagar));
        espera_apagar(caixa, antes);
        if escreve_direto(caixa, &p.troca.texto) {
            manda(&toques(0, "", p.sep));
        } else {
            manda(&toques(0, &p.troca.texto, p.sep));
        }
        return;
    }
    manda(&toques(p.troca.apagar, &p.troca.texto, p.sep));
}

// ---------------------------------------------------------------------------
// a thread que digita, e as teclas apertadas enquanto ela não começou
struct Pedido {
    janela: isize,
    troca: Troca,
    sep: Separador,
}
struct Fila {
    desde: u32,
    teclas: Vec<Toque>,
}
static PENDENTE: AtomicBool = AtomicBool::new(false);
static FILA: Mutex<Option<Fila>> = Mutex::new(None);
static PEDIDOS: OnceLock<SyncSender<Pedido>> = OnceLock::new();

fn trabalha(rx: Receiver<Pedido>) {
    shell::thread_de_gancho();
    while let Ok(p) = rx.recv() {
        // a janela mudou nesse meio-tempo: sem a troca, mas o separador engolido não se perde
        let mesma = unsafe { GetForegroundWindow() }.0 as isize == p.janela;
        if mesma {
            troca_no_app(&p);
        } else {
            manda(&toques(0, "", p.sep));
        }
        // as teclas guardadas, até não chegar mais nenhuma: só então o gancho volta a deixar passar (uma tecla que
        // passasse enquanto as outras saem chegaria antes delas, e um soltar antes do apertar a deixaria presa)
        loop {
            let mut f = FILA.lock().unwrap_or_else(|e| e.into_inner());
            let teclas = f.as_mut().map(|f| std::mem::take(&mut f.teclas)).unwrap_or_default();
            if teclas.is_empty() {
                *f = None;
                PENDENTE.store(false, Ordering::Relaxed);
                break;
            }
            drop(f);
            manda(&teclas);
        }
    }
}
/// true = a tecla fica guardada e sai depois da troca
fn segura(k: &KBDLLHOOKSTRUCT, vk: u32, down: bool, combinacao: bool) -> bool {
    if !PENDENTE.load(Ordering::Relaxed) || combinacao {
        return false;
    }
    let Ok(mut f) = FILA.try_lock() else { return false };
    let Some(f) = f.as_mut() else { return false };
    if f.teclas.len() >= 64 || unsafe { GetTickCount() }.wrapping_sub(f.desde) > 1000 {
        return false;
    }
    f.teclas.push(da_tecla(vk as u16, k.scanCode as u16, k.flags.0 & LLKHF_EXTENDED.0 != 0, !down));
    true
}

// ---------------------------------------------------------------------------
// dentro do gancho
#[derive(Default)]
struct Estado {
    dig: Digitado,
    foco: (isize, isize),
    /// o foco está onde nada é anotado (campo de senha, janela nossa, Ajustes do Sistema)
    fora: bool,
    /// o separador engolido: o soltar dele também é nosso
    engolida: u32,
}
thread_local! {
    static ESTADO: RefCell<Estado> = RefCell::new(Estado::default());
}
fn baixa(vk: VIRTUAL_KEY) -> bool {
    unsafe { GetAsyncKeyState(vk.0 as i32) < 0 }
}
/// campo de senha do Windows (EDIT, RichEdit e os do WinForms/Delphi) ou janela onde trocar atrapalha
unsafe fn foco_de_fora(foco: HWND, ativa: HWND) -> bool {
    const ES_PASSWORD: i32 = 0x20;
    let classe = shell::class_name(foco).to_lowercase();
    (classe.contains("edit") && GetWindowLongW(foco, GWL_STYLE) & ES_PASSWORD != 0)
        || shell::nossa(ativa)
        || shell::class_name(ativa) == "AjustesJanela" // digitar "omw" na própria lista dos Ajustes
}
/// os idiomas escritos com IME (chinês, japonês, coreano, vietnamita): o que está na tela não é o que foi teclado
fn idioma_com_ime(hkl: usize) -> bool {
    matches!(hkl & 0x3FF, 0x04 | 0x11 | 0x12 | 0x2A)
}
enum Lida {
    Letra(char),
    Morta,
    Nada,
}
/// a letra da tecla no layout do app da frente, sem mexer nas teclas mortas dele (ToUnicodeEx com o bit 0x4)
unsafe fn le_tecla(k: &KBDLLHOOKSTRUCT, vk: u32, altgr: bool, hkl: HKL) -> Lida {
    let mut st = [0u8; 256];
    if baixa(VK_SHIFT) {
        st[VK_SHIFT.0 as usize] = 0x80;
    }
    if altgr {
        st[VK_CONTROL.0 as usize] = 0x80;
        st[VK_MENU.0 as usize] = 0x80;
    }
    st[VK_CAPITAL.0 as usize] = (GetKeyState(VK_CAPITAL.0 as i32) & 1) as u8;
    let mut b = [0u16; 8];
    let n = ToUnicodeEx(vk, k.scanCode, &st, &mut b, 4, hkl);
    if n < 0 {
        return Lida::Morta;
    }
    let mut cs = char::decode_utf16(b[..(n as usize).min(8)].iter().copied());
    match (cs.next(), cs.next()) {
        (Some(Ok(c)), None) if !c.is_control() => Lida::Letra(c),
        (None, _) => Lida::Nada,
        (Some(Ok(c)), None) if c.is_control() => Lida::Nada,
        _ => Lida::Morta, // ligadura: não dá para saber quantos apagares ela pede
    }
}
/// uma tecla física vista pelo gancho; true = engolida aqui. `win` = a tecla Windows está apertada
pub unsafe fn tecla(k: &KBDLLHOOKSTRUCT, vk: u32, down: bool, win: bool) -> bool {
    if !LIGADO.load(Ordering::Relaxed) || k.dwExtraInfo == shell::KEY_MARK {
        return false;
    }
    ESTADO.with(|e| {
        let Ok(mut e) = e.try_borrow_mut() else { return false };
        tecla_com(&mut e, k, vk, down, win)
    })
}
unsafe fn tecla_com(e: &mut Estado, k: &KBDLLHOOKSTRUCT, vk: u32, down: bool, win: bool) -> bool {
    if k.flags.0 & LLKHF_INJECTED.0 != 0 {
        e.dig.perde(); // outro programa digitando: a palavra na tela não é mais a que foi vista
        return false;
    }
    let v = VIRTUAL_KEY(vk as u16);
    if vk == e.engolida && vk != 0 {
        e.engolida = 0;
        if !down {
            return true;
        }
    }
    let (ctrl, alt) = (baixa(VK_CONTROL), baixa(VK_MENU));
    let combinacao = win || ctrl || alt || matches!(v, VK_LWIN | VK_RWIN | VK_LCONTROL | VK_RCONTROL | VK_LMENU | VK_RMENU);
    if segura(k, vk, down, combinacao) {
        e.dig.perde();
        return true;
    }
    if !down || jogo::ativo() || matches!(v, VK_SHIFT | VK_LSHIFT | VK_RSHIFT | VK_CONTROL | VK_LCONTROL | VK_RCONTROL | VK_MENU | VK_LMENU | VK_RMENU | VK_LWIN | VK_RWIN | VK_CAPITAL | VK_NUMLOCK | VK_SCROLL) {
        return false;
    }
    // clique (dos ganchos do mouse; sem eles, o "apertado desde a última vez" do Windows): o cursor pode estar noutro lugar
    let botao = [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON].iter().fold(false, |a, b| GetAsyncKeyState(b.0 as i32) != 0 || a);
    if CLIQUE.swap(false, Ordering::Relaxed) || botao {
        e.dig.zera();
    }
    let mut g = GUITHREADINFO { cbSize: std::mem::size_of::<GUITHREADINFO>() as u32, ..Default::default() };
    if GetGUIThreadInfo(0, &mut g).is_err() || g.hwndActive.0.is_null() {
        e.dig.zera();
        e.foco = (0, 0);
        e.fora = true;
        return false;
    }
    let foco = if g.hwndFocus.0.is_null() { g.hwndActive } else { g.hwndFocus };
    let agora = (g.hwndActive.0 as isize, foco.0 as isize);
    if agora != e.foco {
        e.foco = agora;
        e.dig.zera();
        e.fora = foco_de_fora(foco, g.hwndActive);
    }
    let altgr = ctrl && alt;
    if e.fora || win || ctrl != alt || g.flags.0 & (GUI_INMENUMODE.0 | GUI_POPUPMENUMODE.0 | GUI_INMOVESIZE.0) != 0 {
        e.dig.zera();
        return false;
    }
    let ext = k.flags.0 & LLKHF_EXTENDED.0 != 0;
    let como_tecla = Separador::Tecla { vk: vk as u16, scan: k.scanCode as u16, ext };
    let (c, sep) = match v {
        VK_BACK => {
            e.dig.apaga();
            return false;
        }
        VK_RETURN => ('\n', como_tecla),
        VK_TAB => ('\t', como_tecla),
        VK_SPACE => (' ', como_tecla),
        _ => {
            let hkl = GetKeyboardLayout(GetWindowThreadProcessId(foco, None));
            if idioma_com_ime(hkl.0 as usize) {
                e.dig.perde();
                return false;
            }
            match le_tecla(k, vk, altgr, hkl) {
                Lida::Letra(c) => (c, Separador::Letra(c)),
                Lida::Morta => {
                    e.dig.perde();
                    return false;
                }
                Lida::Nada => {
                    e.dig.zera(); // setas, Esc, Del, F1...
                    return false;
                }
            }
        }
    };
    let Ok(lista) = LISTA.try_read() else {
        e.dig.perde();
        return false;
    };
    let Some(troca) = e.dig.digita(c, &lista) else { return false };
    drop(lista);
    if altgr {
        return false; // com o AltGr apertado os apagares sairiam como Ctrl+Alt+Backspace
    }
    let Some(tx) = PEDIDOS.get() else { return false };
    let Ok(mut f) = FILA.try_lock() else { return false };
    *f = Some(Fila { desde: GetTickCount(), teclas: Vec::new() });
    PENDENTE.store(true, Ordering::Relaxed);
    if tx.try_send(Pedido { janela: GetForegroundWindow().0 as isize, troca, sep }).is_err() {
        *f = None;
        PENDENTE.store(false, Ordering::Relaxed);
        return false;
    }
    e.engolida = vk;
    true
}

/// relê o ajuste e a lista (na partida e quando o Ajustes muda)
pub fn sync() {
    let on = shell::setting("text_replacement", "0") == "1" && !shell::foto();
    if on {
        let nova = lista_de(substituicoes::ler(&substituicoes::caminho()));
        *LISTA.write().unwrap_or_else(|e| e.into_inner()) = nova;
        PEDIDOS.get_or_init(|| {
            let (tx, rx) = sync_channel(4);
            std::thread::spawn(move || trabalha(rx));
            tx
        });
    }
    LIGADO.store(on, Ordering::Relaxed);
}

#[cfg(test)]
mod testes {
    use super::*;

    fn lista() -> Vec<(Vec<char>, String)> {
        [("omw", "On my way!"), ("btw", "by the way"), ("(c)", "©"), ("->", "→"), (":-", "x"), (":-)", "🙂")].iter().map(|(a, t)| (a.chars().collect(), t.to_string())).collect()
    }
    /// digita tudo ('\u{8}' = Backspace) e devolve a última troca
    fn digita(t: &str) -> Option<Troca> {
        let (l, mut d, mut r) = (lista(), Digitado::default(), None);
        for c in t.chars() {
            if c == '\u{8}' {
                d.apaga();
                r = None;
            } else {
                r = d.digita(c, &l);
            }
        }
        r
    }
    fn troca(apagar: usize, texto: &str) -> Option<Troca> {
        Some(Troca { apagar, texto: texto.into() })
    }

    #[test]
    fn troca_no_separador() {
        for s in [' ', '\n', '\t', '.', ',', '!', '?', ')'] {
            assert_eq!(digita(&format!("omw{s}")), troca(3, "On my way!"), "{s:?}");
        }
        assert_eq!(digita("ola omw "), troca(3, "On my way!"));
        assert_eq!(digita("(omw)"), troca(3, "On my way!"));
        assert_eq!(digita("omw"), None);
    }
    #[test]
    fn so_palavra_inteira() {
        for t in ["momw ", "omwx ", "omw's ", "my_omw ", "ómw ", "omw_ "] {
            assert_eq!(digita(t), None, "{t}");
        }
    }
    #[test]
    fn maiusculas() {
        assert_eq!(digita("OMW "), troca(3, "On my way!"));
        assert_eq!(digita("Btw,"), troca(3, "By the way"));
        assert_eq!(digita("btw,"), troca(3, "by the way"));
    }
    #[test]
    fn atalho_com_pontuacao() {
        assert_eq!(digita("(c) "), troca(3, "©"));
        assert_eq!(digita("a-> "), troca(2, "→"));
        assert_eq!(digita(":-) "), troca(3, "🙂"));
        assert_eq!(digita(":- "), troca(2, "x"));
    }
    #[test]
    fn apagar_uma_letra() {
        assert_eq!(digita("omx\u{8}w "), troca(3, "On my way!"));
        // apagou o espaço: o que vem antes do cursor ("ola") já não está na memória
        assert_eq!(digita("ola \u{8}omw "), None);
        assert_eq!(digita("ola \u{8} omw "), troca(3, "On my way!"));
    }
    #[test]
    fn depois_de_tecla_morta_espera_o_separador() {
        let l = lista();
        let mut d = Digitado::default();
        d.perde();
        for c in "omw ".chars() {
            assert!(d.digita(c, &l).is_none());
        }
        for c in "omw".chars() {
            d.digita(c, &l);
        }
        assert!(d.digita(' ', &l).is_some());
        assert!(d.palavra.is_empty());
    }
    #[test]
    fn palavra_sem_fim_nao_cresce() {
        let l = lista();
        let mut d = Digitado::default();
        for _ in 0..1000 {
            d.digita('a', &l);
        }
        assert!(d.palavra.len() <= MAX_PALAVRA && d.cega);
    }
    #[test]
    fn ordem_dos_toques() {
        let v = toques(2, "a😀", Separador::Tecla { vk: VK_RETURN.0, scan: 0x1C, ext: false });
        // 2 apagares, 1 + 2 unidades UTF-16 e o Enter, cada um descendo e subindo
        assert_eq!(v.len(), (2 + 3 + 1) * 2);
        assert_eq!((v[0].vk, v[1].flags), (VK_BACK.0, KEYEVENTF_KEYUP.0));
        assert_eq!((v[4].vk, v[4].scan, v[4].flags), (0, 'a' as u16, KEYEVENTF_UNICODE.0));
        assert_eq!((v[6].scan, v[8].scan), (0xD83D, 0xDE00));
        assert_eq!((v[10].vk, v[11].flags), (VK_RETURN.0, KEYEVENTF_KEYUP.0));
        let v = toques(0, "", Separador::Letra('!'));
        assert_eq!((v.len(), v[0].scan), (2, '!' as u16));
    }
    #[test]
    fn ime_fica_de_fora() {
        assert!(idioma_com_ime(0x0411_0411) && idioma_com_ime(0x0804_0804) && idioma_com_ime(0x0412_0412));
        assert!(!idioma_com_ime(0x0409_0409) && !idioma_com_ime(0x0416_0416));
    }
}
