//! Substituições de Texto (Ajustes do Sistema > Teclado do macOS): a lista do %APPDATA%\Shell\substituicoes.txt, lida pelo
//! Shell (shell\src\substituir.rs) e editada no Ajustes. Uma por linha, "atalho<TAB>texto", UTF-8; linha sem TAB é ignorada.
use std::io;
use std::path::{Path, PathBuf};

const MAX_ITENS: usize = 1000;
const MAX_ATALHO: usize = 32;
const MAX_TEXTO: usize = 2000;

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub atalho: String,
    pub texto: String,
}

/// o atalho sem espaços em volta e o texto numa linha só; None se não der para usar
pub fn item(atalho: &str, texto: &str) -> Option<Item> {
    let atalho = atalho.trim();
    let texto: String = texto.trim().chars().map(|c| if c.is_control() { ' ' } else { c }).take(MAX_TEXTO).collect();
    let n = atalho.chars().count();
    if n == 0 || n > MAX_ATALHO || atalho.chars().any(|c| c.is_whitespace() || c.is_control()) || texto.is_empty() {
        return None;
    }
    Some(Item { atalho: atalho.to_string(), texto })
}
/// o que vem de fábrica, como no macOS
pub fn padrao() -> Vec<Item> {
    item("omw", "On my way!").into_iter().collect()
}
/// tolerante: BOM, CRLF e linhas estragadas não atrapalham; atalho repetido (sem ver maiúsculas): vale o primeiro
pub fn interpretar(t: &str) -> Vec<Item> {
    let mut v: Vec<Item> = Vec::new();
    for l in t.strip_prefix('\u{feff}').unwrap_or(t).lines() {
        let Some(it) = l.split_once('\t').and_then(|(a, b)| item(a, b)) else { continue };
        if v.len() < MAX_ITENS && !tem(&v, &it.atalho) {
            v.push(it);
        }
    }
    v
}
pub fn tem(v: &[Item], atalho: &str) -> bool {
    let a = atalho.to_lowercase();
    v.iter().any(|x| x.atalho.to_lowercase() == a)
}
pub fn serializar(v: &[Item]) -> String {
    let mut s = String::from("\u{feff}");
    for it in v {
        s += &format!("{}\t{}\r\n", it.atalho, it.texto);
    }
    s
}
pub fn caminho() -> PathBuf {
    crate::data_path("substituicoes.txt")
}
/// sem arquivo, a lista de fábrica (nada é gravado); um arquivo vazio é uma lista vazia de propósito
pub fn ler(p: &Path) -> Vec<Item> {
    match std::fs::read(p) {
        Ok(b) => interpretar(&String::from_utf8_lossy(&b)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => padrao(),
        Err(_) => Vec::new(),
    }
}
pub fn gravar(p: &Path, v: &[Item]) -> io::Result<()> {
    crate::ajustes::gravar_texto_atomico(p, serializar(v).as_bytes())
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn vai_e_volta() {
        let v = vec![item("omw", "On my way!").unwrap(), item(":)", "😀 ok").unwrap()];
        assert_eq!(interpretar(&serializar(&v)), v);
        assert!(interpretar("\u{feff}").is_empty());
    }
    #[test]
    fn linhas_estragadas_ficam_de_fora() {
        let v = interpretar("sem tab\n\tsem atalho\ncom espaco aqui\tx\nabc\t\n btw \t by the way \r\nBTW\toutra\n");
        assert_eq!(v, vec![item("btw", "by the way").unwrap()]);
    }
    #[test]
    fn texto_vira_uma_linha_so() {
        assert_eq!(item("a", "x\ty\nz").unwrap().texto, "x y z");
        assert!(item(&"a".repeat(33), "x").is_none());
    }
    #[test]
    fn sem_arquivo_vale_a_lista_de_fabrica() {
        let p = std::env::temp_dir().join(format!("wacos-subst-{}.txt", std::process::id()));
        let _ = std::fs::remove_file(&p);
        assert_eq!(ler(&p), padrao());
        gravar(&p, &[]).unwrap();
        assert!(ler(&p).is_empty());
        let _ = std::fs::remove_file(&p);
    }
}
