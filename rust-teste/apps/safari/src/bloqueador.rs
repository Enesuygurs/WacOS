//! Bloqueador de anúncios e rastreadores: as listas EasyList (anúncios) e EasyPrivacy (rastreadores), baixadas e
//! atualizadas a cada 4 dias numa thread, e as regras de domínio delas (`||servidor.com^`, com as exceções `@@||...^`)
//! conferidas em cada pedido da página (WebResourceRequested do motor, em web.rs). Junta com a lista de rastreadores
//! que o Safari já tinha (dados::RASTREADORES), que conta no Relatório de Privacidade.
//!
//! Só as regras de domínio inteiro entram: são a maioria dos servidores de anúncio e não quebram as páginas. As regras
//! de caminho, de expressão e as de esconder elementos (##) ficam de fora. Pedido para o próprio site da página (ir ao
//! site do anunciante) nunca é bloqueado. Cada site pode desligar o bloqueador (dados::bloqueador_excecoes).

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};

use crate::{a, dados};

/// as regras lidas: bloquear (anúncio ou rastreador) e as exceções
#[derive(Default)]
pub struct Regras {
    pub anuncios: HashSet<String>,
    pub rastreadores: HashSet<String>,
    pub excecoes: HashSet<String>,
}
static REGRAS: RwLock<Option<Arc<Regras>>> = RwLock::new(None);

/// (arquivo, servidor, caminho)
const LISTAS: [(&str, &str, &str); 2] = [("easylist.txt", "easylist.to", "/easylist/easylist.txt"), ("easyprivacy.txt", "easylist.to", "/easylist/easyprivacy.txt")];

fn pasta() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(dados::pasta);
    let p = base.join("WacOS").join("Safari").join("Listas");
    let _ = std::fs::create_dir_all(&p);
    p
}

/// `||servidor.com^` (com ou sem opções) -> "servidor.com"; o resto (caminho, curinga, regra de um site só) não
fn dominio_da_regra(l: &str) -> Option<String> {
    let r = l.strip_prefix("||")?;
    let fim = r.find('^')?;
    let (d, depois) = (&r[..fim], &r[fim + 1..]);
    // depois do ^ só pode vir nada, "|" ou as opções ($...): "||a.com^/x" é regra de caminho
    if !(depois.is_empty() || depois == "|" || depois.starts_with('$')) {
        return None;
    }
    // regra de um site só (domain=) ou que mexe em outra coisa (csp, redirecionar, tirar parâmetro): fica de fora
    if ["domain=", "csp", "redirect", "removeparam", "rewrite", "replace", "~third-party", "first-party", "1p", "header", "permissions"].iter().any(|o| depois.contains(o)) {
        return None;
    }
    if d.is_empty() || d.contains(['*', '/', ':']) || !d.contains('.') {
        return None;
    }
    Some(d.to_ascii_lowercase())
}
fn ler_lista(caminho: &PathBuf, bloq: &mut HashSet<String>, exc: &mut HashSet<String>) {
    let Ok(s) = std::fs::read_to_string(caminho) else { return };
    for l in s.lines() {
        let l = l.trim();
        if l.is_empty() || l.starts_with('!') || l.starts_with('[') || l.contains("##") || l.contains("#@#") || l.contains("#?#") {
            continue;
        }
        if let Some(e) = l.strip_prefix("@@") {
            if let Some(d) = dominio_da_regra(e) {
                exc.insert(d);
            }
        } else if let Some(d) = dominio_da_regra(l) {
            bloq.insert(d);
        }
    }
}
/// lê os arquivos já baixados (numa thread: são milhares de linhas)
fn carregar_arquivos() {
    let mut r = Regras::default();
    let p = pasta();
    ler_lista(&p.join(LISTAS[0].0), &mut r.anuncios, &mut r.excecoes);
    ler_lista(&p.join(LISTAS[1].0), &mut r.rastreadores, &mut r.excecoes);
    if let Ok(mut g) = REGRAS.write() {
        *g = Some(Arc::new(r));
    }
}

/// a 1ª janela: lê as listas e, se tiverem mais de 4 dias (ou não existirem), baixa de novo e lê outra vez
pub fn iniciar() {
    if !a().ajustes.bloquear_anuncios {
        return;
    }
    std::thread::spawn(|| {
        carregar_arquivos();
        let p = pasta();
        let velha = |f: &PathBuf| std::fs::metadata(f).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).map(|d| d.as_secs() > 4 * 86400).unwrap_or(true);
        let mut baixou = false;
        for (arq, host, caminho) in LISTAS {
            let f = p.join(arq);
            if !velha(&f) {
                continue;
            }
            if let Some(b) = comum::rede::get(host, caminho, "Mozilla/5.0 (Windows NT 10.0; Win64; x64) Safari", 16 * 1024 * 1024) {
                // só grava uma lista de verdade (uma página de erro não apaga a que já tinha)
                if b.len() > 10_000 && b.starts_with(b"[Adblock") {
                    let tmp = f.with_extension("tmp");
                    if std::fs::write(&tmp, &b).is_ok() && std::fs::rename(&tmp, &f).is_ok() {
                        baixou = true;
                    }
                }
            }
        }
        if baixou {
            carregar_arquivos();
        }
    });
}

/// o servidor e os de cima dele: "a.b.ads.com" -> "a.b.ads.com", "b.ads.com", "ads.com"
fn e_os_de_cima(h: &str) -> impl Iterator<Item = &str> {
    let mut resto = Some(h);
    std::iter::from_fn(move || {
        let atual = resto?;
        resto = atual.split_once('.').map(|x| x.1).filter(|r| r.contains('.'));
        Some(atual)
    })
}
fn servidor(url: &str) -> String {
    let sem = url.split_once("://").map(|x| x.1).unwrap_or(url);
    let h = sem.split(['/', '?', '#']).next().unwrap_or("");
    let h = h.rsplit_once('@').map(|x| x.1).unwrap_or(h);
    let h = if h.starts_with('[') { h } else { h.split(':').next().unwrap_or(h) };
    h.trim_end_matches('.').to_ascii_lowercase()
}

/// o que fazer com um pedido da página: Some(true) = rastreador, Some(false) = anúncio, None = deixa passar
pub fn bloquear(url: &str, pagina: &str) -> Option<bool> {
    let h = servidor(url);
    if h.is_empty() {
        return None;
    }
    let site = servidor(pagina);
    // o próprio site (ou um subdomínio dele) nunca: é a página que o usuário abriu
    let base_site = site.trim_start_matches("www.");
    if !base_site.is_empty() && (h == base_site || h.ends_with(&format!(".{base_site}"))) {
        return None;
    }
    let g = REGRAS.read().ok()?;
    let r = g.as_ref()?;
    if e_os_de_cima(&h).any(|d| r.excecoes.contains(d)) {
        return None;
    }
    if e_os_de_cima(&h).any(|d| r.rastreadores.contains(d)) {
        return Some(true);
    }
    if e_os_de_cima(&h).any(|d| r.anuncios.contains(d)) {
        return Some(false);
    }
    None
}

/// o site está na lista dos que desligaram o bloqueador?
pub fn desligado_em(pagina: &str) -> bool {
    let d = dados::dominio(pagina);
    !d.is_empty() && dados::bloqueador_excecoes().iter().any(|x| *x == d)
}

/// quantas regras estão valendo (Ajustes > Privacidade)
pub fn total_regras() -> usize {
    REGRAS.read().ok().and_then(|g| g.as_ref().map(|r| r.anuncios.len() + r.rastreadores.len())).unwrap_or(0)
}

#[cfg(test)]
mod testes {
    use super::*;
    #[test]
    fn regras() {
        assert_eq!(dominio_da_regra("||ads.exemplo.com^").as_deref(), Some("ads.exemplo.com"));
        assert_eq!(dominio_da_regra("||ads.exemplo.com^$third-party").as_deref(), Some("ads.exemplo.com"));
        assert_eq!(dominio_da_regra("||exemplo.com^$domain=site.com"), None);
        assert_eq!(dominio_da_regra("||exemplo.com/ads/^"), None);
        assert_eq!(dominio_da_regra("||exemplo.com^/x"), None);
        assert_eq!(e_os_de_cima("a.b.ads.com").collect::<Vec<_>>(), vec!["a.b.ads.com", "b.ads.com", "ads.com"]);
        assert_eq!(servidor("https://user@Ads.Exemplo.com:8080/x?y"), "ads.exemplo.com");
    }
}
