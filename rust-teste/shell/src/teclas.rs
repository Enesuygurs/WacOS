//! Atalhos de teclado escolhidos pelo usuário (pedido de 02/12/2026, issue #568: "deixe o usuário colocar qual tecla
//! quiser no Launchpad, Spotlight e todos os outros recursos"). Cada ação pode ter um atalho próprio no ajustes.txt
//! (`atalho_<ação>` = "ctrl+alt+shift+win+<código da tecla>", gravado pelos Ajustes > Teclado), que vale antes dos
//! atalhos fixos; e a tecla Windows sozinha abre a ação de `tecla_win_sozinha` (padrão: Launchpad).
use std::sync::atomic::{AtomicU32, AtomicU8, Ordering};
use std::sync::RwLock;

use crate::shell;

/// as ações, na mesma ordem dos Ajustes (o índice + 1 é o código guardado no gancho; 0 = nada)
pub const ACOES: [&str; 14] = ["launchpad", "spotlight", "mission", "siri", "ilha_ia", "central", "notificacoes", "ajustes", "finder", "mesa", "captura", "monitor", "bloquear", "estante"];

pub const CTRL: u8 = 1;
pub const ALT: u8 = 2;
pub const SHIFT: u8 = 4;
pub const WIN: u8 = 8;

#[derive(Clone, Copy)]
pub struct Atalho {
    pub mods: u8,
    pub vk: u32,
    pub acao: u8,
}

static TABELA: RwLock<Vec<Atalho>> = RwLock::new(Vec::new());
/// os atalhos próprios (comum::atalhos_proprios): o código no gancho é PROPRIO + o índice nesta lista
static PROPRIOS: RwLock<Vec<comum::atalhos_proprios::Atalho>> = RwLock::new(Vec::new());
pub const PROPRIO: u8 = 100;
static WIN_SOZINHA: AtomicU8 = AtomicU8::new(1);
/// issue #1147: as ações com atalho escolhido pelo usuário (um bit por índice de ACOES)
static TROCADAS: AtomicU32 = AtomicU32::new(0);

/// "ctrl+win+75" → (mods, vk)
pub fn le(s: &str) -> Option<(u8, u32)> {
    let mut mods = 0u8;
    let mut vk = 0u32;
    for p in s.split('+').map(|x| x.trim().to_ascii_lowercase()) {
        match p.as_str() {
            "ctrl" => mods |= CTRL,
            "alt" => mods |= ALT,
            "shift" => mods |= SHIFT,
            "win" => mods |= WIN,
            n => vk = n.parse().ok()?,
        }
    }
    (vk != 0).then_some((mods, vk))
}

/// Win+L fica reservado ao bloqueio do Windows: gravado numa ação, não vale (os Ajustes mostram o atalho padrão)
fn reservado(mods: u8, vk: u32) -> bool {
    mods == WIN && vk == 0x4C
}

/// os bits das ações da tabela que trocaram de atalho
fn bits_trocadas(t: &[Atalho]) -> u32 {
    t.iter().filter(|a| (1..=ACOES.len() as u8).contains(&a.acao) && !reservado(a.mods, a.vk)).fold(0, |b, a| b | 1 << (a.acao - 1))
}

/// issue #1147: a ação tem um atalho escolhido pelo usuário? Então o atalho padrão dela deixa de ser nosso e volta para
/// o Windows (Win+S, Win+Tab...), como os Ajustes mostram: o novo no lugar do padrão
pub fn trocada(acao: &str) -> bool {
    let b = TROCADAS.load(Ordering::Relaxed);
    b != 0 && ACOES.iter().position(|a| *a == acao).is_some_and(|i| b & (1 << i) != 0)
}

/// relê os ajustes (na partida e quando o ajustes.txt muda)
pub fn recarregar() {
    let mut v = Vec::new();
    for (i, a) in ACOES.iter().enumerate() {
        if let Some((mods, vk)) = le(&shell::setting(&format!("atalho_{a}"), "")) {
            v.push(Atalho { mods, vk, acao: i as u8 + 1 });
        }
    }
    // os próprios vêm depois: o mesmo atalho numa ação fixa ganha (os Ajustes já tiram a repetição ao gravar)
    let proprios = comum::atalhos_proprios::ler(&shell::setting(comum::atalhos_proprios::CHAVE, ""));
    for (i, a) in proprios.iter().enumerate() {
        if let Some((mods, vk)) = le(&a.teclas) {
            if !v.iter().any(|x| x.mods == mods && x.vk == vk) {
                v.push(Atalho { mods, vk, acao: PROPRIO + i as u8 });
            }
        }
    }
    if let Ok(mut p) = PROPRIOS.write() {
        *p = proprios;
    }
    TROCADAS.store(bits_trocadas(&v), Ordering::Relaxed);
    if let Ok(mut t) = TABELA.write() {
        *t = v;
    }
    let s = shell::setting("tecla_win_sozinha", "launchpad");
    let w = if s == "nada" { 0 } else { ACOES.iter().position(|a| *a == s).map(|i| i as u8 + 1).unwrap_or(1) };
    WIN_SOZINHA.store(w, Ordering::Relaxed);
}

/// dentro do gancho: a ação do atalho apertado (só teclas que não são modificadoras)
pub fn procura(mods: u8, vk: u32) -> Option<u8> {
    if reservado(mods, vk) {
        return None;
    }
    let t = TABELA.try_read().ok()?;
    t.iter().find(|a| a.mods == mods && a.vk == vk).map(|a| a.acao)
}

pub fn win_sozinha() -> u8 {
    WIN_SOZINHA.load(Ordering::Relaxed)
}

pub fn tem_atalhos() -> bool {
    TABELA.try_read().map(|t| !t.is_empty()).unwrap_or(false)
}

/// o atalho próprio de índice `i` (na thread da interface: o gancho só posta a mensagem)
pub fn proprio(i: usize) -> Option<comum::atalhos_proprios::Atalho> {
    PROPRIOS.read().ok()?.get(i).cloned()
}

/// roda o atalho próprio `i` (na thread da interface do Shell, pela mensagem que o gancho posta)
pub fn executa_proprio(i: usize) {
    use comum::atalhos_proprios::Tipo;
    use comum::windows::Win32::UI::WindowsAndMessaging::*;
    let Some(a) = proprio(i) else { return };
    let alvo = a.alvo.trim().trim_matches('"').to_string();
    match a.tipo {
        Tipo::Abrir => shell::abrir(None, &alvo, "", "", SW_SHOWNORMAL),
        Tipo::Comando => {
            let pasta = std::env::var("USERPROFILE").unwrap_or_default();
            shell::abrir(None, "cmd.exe", &format!("/c {}", a.alvo.trim()), &pasta, SW_HIDE);
        }
        Tipo::Alternar => {
            let t = alvo.to_lowercase();
            let nome = t.rsplit(['\\', '/']).next().unwrap_or("").to_string();
            let casa = |x: &str| !x.is_empty() && (x == t || (!nome.is_empty() && x.rsplit(['\\', '/']).next() == Some(nome.as_str())));
            match crate::apps::list().iter_mut().find(|ap| !ap.wins.is_empty() && (casa(&ap.exe) || casa(&ap.launch.to_lowercase()))) {
                Some(ap) => crate::apps::activate(ap),
                None => shell::abrir(None, &alvo, "", "", SW_SHOWNORMAL),
            }
        }
        Tipo::ProximaTela | Tipo::Esquerda | Tipo::Direita | Tipo::CimaEsq | Tipo::CimaDir | Tipo::BaixoEsq | Tipo::BaixoDir | Tipo::Centro | Tipo::Maximizar => unsafe {
            let fg = GetForegroundWindow();
            if fg.0.is_null() {
                return;
            }
            let root = GetAncestor(fg, GA_ROOT);
            if root.0.is_null() || crate::apps::is_shell_window(root) || GetWindowLongW(root, GWL_STYLE) as u32 & WS_THICKFRAME.0 == 0 {
                return;
            }
            if a.tipo == Tipo::ProximaTela {
                crate::encaixe::proxima_tela(root);
            } else {
                crate::encaixe::encaixar(root, a.tipo.id());
            }
        },
        Tipo::ModoEscuro => crate::central::ilha_escuro(),
        Tipo::Tocar => crate::atalhos::media_command("", "", 0),
        Tipo::Proxima => crate::atalhos::media_command("", "", 1),
        Tipo::Anterior => crate::atalhos::media_command("", "", 2),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_custom_shortcut_with_modifiers() {
        assert_eq!(le("alt+32"), Some((ALT, 32)));
        assert_eq!(le("ctrl+shift+win+75"), Some((CTRL | SHIFT | WIN, 75)));
        assert_eq!(le(""), None);
        assert_eq!(le("alt"), None);
    }

    #[test]
    fn atalho_trocado_libera_o_padrao_so_da_acao_dele() {
        let bit = |a: &str| 1u32 << ACOES.iter().position(|x| *x == a).unwrap();
        let cod = |a: &str| ACOES.iter().position(|x| *x == a).unwrap() as u8 + 1;
        let t = [
            Atalho { mods: CTRL | SHIFT, vk: 0x42, acao: cod("siri") },
            Atalho { mods: CTRL | SHIFT, vk: 0x56, acao: cod("mission") },
            // um atalho próprio não é uma ação fixa
            Atalho { mods: CTRL, vk: 0x4B, acao: PROPRIO },
            // Win+L é do Windows: a ação continua no atalho padrão
            Atalho { mods: WIN, vk: 0x4C, acao: cod("finder") },
        ];
        assert_eq!(bits_trocadas(&t), bit("siri") | bit("mission"));
        assert_eq!(bits_trocadas(&[]), 0);
    }
}
