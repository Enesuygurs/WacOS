//! Atalhos próprios (opcional, desligado até a pessoa criar um): teclas gravadas em Ajustes > Teclado que abrem um app,
//! arquivo, pasta ou site, rodam um comando, trazem um app para a frente (ou o abrem, se fechado), encaixam a janela da
//! frente, alternam o modo escuro ou mandam teclas de mídia. A lista fica no ajustes.txt (`atalhos_proprios`) como
//! "ctrl+win+75;abrir;C:\x\y.exe|alt+win+37;esquerda;" (teclas;tipo;alvo, com % e | do alvo escapados); o Shell
//! (shell/src/teclas.rs) e o Ajustes usam este formato.
use crate::tr_pick;

pub const CHAVE: &str = "atalhos_proprios";
/// teto da lista (o código no gancho é 100 + índice e cabe num u8)
pub const MAX: usize = 64;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tipo {
    Abrir,
    Comando,
    Alternar,
    Esquerda,
    Direita,
    CimaEsq,
    CimaDir,
    BaixoEsq,
    BaixoDir,
    Centro,
    Maximizar,
    ProximaTela,
    ModoEscuro,
    Tocar,
    Proxima,
    Anterior,
}
pub const TIPOS: [Tipo; 16] = [
    Tipo::Abrir,
    Tipo::Comando,
    Tipo::Alternar,
    Tipo::Esquerda,
    Tipo::Direita,
    Tipo::CimaEsq,
    Tipo::CimaDir,
    Tipo::BaixoEsq,
    Tipo::BaixoDir,
    Tipo::Centro,
    Tipo::Maximizar,
    Tipo::ProximaTela,
    Tipo::ModoEscuro,
    Tipo::Tocar,
    Tipo::Proxima,
    Tipo::Anterior,
];

impl Tipo {
    pub fn id(self) -> &'static str {
        match self {
            Tipo::Abrir => "abrir",
            Tipo::Comando => "comando",
            Tipo::Alternar => "alternar",
            Tipo::Esquerda => "esquerda",
            Tipo::Direita => "direita",
            Tipo::CimaEsq => "cima_esq",
            Tipo::CimaDir => "cima_dir",
            Tipo::BaixoEsq => "baixo_esq",
            Tipo::BaixoDir => "baixo_dir",
            Tipo::Centro => "centro",
            Tipo::Maximizar => "maximizar",
            Tipo::ProximaTela => "proxima_tela",
            Tipo::ModoEscuro => "modo_escuro",
            Tipo::Tocar => "tocar",
            Tipo::Proxima => "proxima",
            Tipo::Anterior => "anterior",
        }
    }
    pub fn from_id(s: &str) -> Option<Tipo> {
        TIPOS.iter().copied().find(|t| t.id() == s)
    }
    pub fn nome(self) -> String {
        match self {
            Tipo::Abrir => tr_pick("Abrir app, arquivo, pasta ou site", "Open app, file, folder or website"),
            Tipo::Comando => tr_pick("Executar comando", "Run command"),
            Tipo::Alternar => tr_pick("Trazer app (abre se fechado)", "Switch to app (launch if closed)"),
            Tipo::Esquerda => tr_pick("Janela: metade esquerda", "Window: left half"),
            Tipo::Direita => tr_pick("Janela: metade direita", "Window: right half"),
            Tipo::CimaEsq => tr_pick("Janela: canto superior esquerdo", "Window: top left"),
            Tipo::CimaDir => tr_pick("Janela: canto superior direito", "Window: top right"),
            Tipo::BaixoEsq => tr_pick("Janela: canto inferior esquerdo", "Window: bottom left"),
            Tipo::BaixoDir => tr_pick("Janela: canto inferior direito", "Window: bottom right"),
            Tipo::Centro => tr_pick("Janela: centralizar", "Window: center"),
            Tipo::Maximizar => tr_pick("Janela: preencher", "Window: fill"),
            Tipo::ProximaTela => tr_pick("Janela: próxima tela", "Window: next display"),
            Tipo::ModoEscuro => tr_pick("Alternar modo escuro", "Toggle dark mode"),
            Tipo::Tocar => tr_pick("Mídia: tocar/pausar", "Media: play/pause"),
            Tipo::Proxima => tr_pick("Mídia: próxima", "Media: next"),
            Tipo::Anterior => tr_pick("Mídia: anterior", "Media: previous"),
        }
    }
    /// precisa de um alvo (caminho, endereço ou comando)
    pub fn usa_alvo(self) -> bool {
        matches!(self, Tipo::Abrir | Tipo::Comando | Tipo::Alternar)
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Atalho {
    /// "ctrl+alt+shift+win+<código da tecla>", como os atalhos das ações fixas
    pub teclas: String,
    pub tipo: Tipo,
    pub alvo: String,
}

/// "ctrl+win+75" bem formado: modificadores conhecidos e um código de tecla de 1 a 254 no fim
pub fn teclas_validas(s: &str) -> bool {
    let partes: Vec<&str> = s.split('+').collect();
    let Some((ult, mods)) = partes.split_last() else { return false };
    let vk_ok = ult.parse::<u32>().map(|v| (1..=254).contains(&v)).unwrap_or(false);
    vk_ok && mods.iter().all(|m| matches!(*m, "ctrl" | "alt" | "shift" | "win"))
}

fn esc(s: &str) -> String {
    s.replace('%', "%25").replace('|', "%7C").replace('\r', "%0D").replace('\n', "%0A")
}
fn unesc(s: &str) -> String {
    s.replace("%0A", "\n").replace("%0D", "\r").replace("%7C", "|").replace("%25", "%")
}

pub fn ler(v: &str) -> Vec<Atalho> {
    let mut l: Vec<Atalho> = Vec::new();
    for item in v.split('|') {
        let mut p = item.splitn(3, ';');
        let (Some(teclas), Some(tipo)) = (p.next(), p.next()) else { continue };
        let teclas = teclas.trim().to_ascii_lowercase();
        let alvo = unesc(p.next().unwrap_or("").trim());
        let Some(tipo) = Tipo::from_id(tipo.trim()) else { continue };
        if !teclas_validas(&teclas) || (tipo.usa_alvo() && alvo.is_empty()) || l.iter().any(|a| a.teclas == teclas) {
            continue;
        }
        l.push(Atalho { teclas, tipo, alvo: if tipo.usa_alvo() { alvo } else { String::new() } });
        if l.len() >= MAX {
            break;
        }
    }
    l
}

pub fn gravar(l: &[Atalho]) -> String {
    l.iter().take(MAX).map(|a| format!("{};{};{}", a.teclas, a.tipo.id(), esc(&a.alvo))).collect::<Vec<_>>().join("|")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ida_e_volta() {
        let l = vec![
            Atalho { teclas: "ctrl+win+75".into(), tipo: Tipo::Abrir, alvo: "C:\\a|b%c;d.exe".into() },
            Atalho { teclas: "alt+win+37".into(), tipo: Tipo::Esquerda, alvo: String::new() },
            Atalho { teclas: "ctrl+shift+84".into(), tipo: Tipo::Comando, alvo: "echo a | clip".into() },
        ];
        assert_eq!(ler(&gravar(&l)), l);
    }

    #[test]
    fn vazio_e_lixo() {
        assert!(ler("").is_empty());
        assert!(ler("xyz|;;|ctrl+win;abrir;x|ctrl+win+0;centro;|ctrl+foo+75;centro;").is_empty());
        // tipo com alvo e sem alvo: descartado
        assert!(ler("ctrl+win+75;abrir;").is_empty());
        // tipo desconhecido
        assert!(ler("ctrl+win+75;voar;").is_empty());
    }

    #[test]
    fn repetido_fica_o_primeiro() {
        let l = ler("ctrl+win+75;centro;|CTRL+WIN+75;maximizar;");
        assert_eq!(l.len(), 1);
        assert_eq!(l[0].tipo, Tipo::Centro);
    }

    #[test]
    fn tipos_tem_ids_unicos() {
        for t in TIPOS {
            assert_eq!(Tipo::from_id(t.id()), Some(t));
        }
    }

    #[test]
    fn valida_teclas() {
        assert!(teclas_validas("124"));
        assert!(teclas_validas("ctrl+alt+shift+win+75"));
        assert!(!teclas_validas("ctrl+win"));
        assert!(!teclas_validas("ctrl+win+300"));
        assert!(!teclas_validas(""));
    }
}
