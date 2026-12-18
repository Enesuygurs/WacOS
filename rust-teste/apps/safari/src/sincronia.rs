//! Sincronizar entre computadores sem servidor próprio: cada PC grava um arquivo seu numa pasta que a nuvem do usuário
//! já sincroniza (OneDrive, Dropbox ou Google Drive, achados sozinhos, ou outra pasta escolhida):
//! `<pasta>\WacOS Safari\<perfil>\<computador>.json`. Ao abrir (e no "Sincronizar Agora") o Safari lê os arquivos dos
//! outros PCs e junta: favoritos e Lista de Leitura pelo endereço, histórico pela visita (data e endereço), senhas
//! pelo id (ou site e usuário) ficando a mudança mais nova. Nada é apagado e nada duplica. As abas abertas dos outros
//! PCs aparecem em Histórico > Abas de Outros Computadores.
//!
//! As senhas só entram se o usuário ligar, cifradas com AES-256-GCM e uma chave tirada da frase que ele digita
//! (PBKDF2-SHA256, 200 mil voltas): o DPAPI só abre no PC que cifrou. A frase fica neste PC cifrada com o DPAPI.

use std::path::{Path, PathBuf};

use comum::windows::core::*;
use comum::windows::Win32::Foundation::HWND;
use comum::windows::Win32::Security::Cryptography::*;
use serde_json::{json, Value};

use crate::dados::{self, Link};
use crate::senhas::{self, Senha};
use crate::{a, texto::t};

// ------------------------------------------------------------------ onde
/// as pastas de nuvem deste PC: (nome, caminho)
pub fn nuvens() -> Vec<(String, String)> {
    let mut v: Vec<(String, String)> = Vec::new();
    let mut por = |nome: &str, p: PathBuf| {
        if p.is_dir() && !v.iter().any(|x| Path::new(&x.1) == p) {
            v.push((nome.to_string(), p.to_string_lossy().into_owned()));
        }
    };
    for k in ["OneDrive", "OneDriveConsumer", "OneDriveCommercial"] {
        if let Some(p) = std::env::var_os(k) {
            por("OneDrive", PathBuf::from(p));
        }
    }
    let casa = std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_default();
    // Dropbox: o info.json diz onde fica (ou a pasta padrão)
    let info = std::env::var_os("LOCALAPPDATA").map(|l| PathBuf::from(l).join("Dropbox").join("info.json"));
    if let Some(j) = info.and_then(|f| std::fs::read_to_string(f).ok()).and_then(|s| serde_json::from_str::<Value>(&s).ok()) {
        for k in ["personal", "business"] {
            if let Some(p) = j.pointer(&format!("/{k}/path")).and_then(|x| x.as_str()) {
                por("Dropbox", PathBuf::from(p));
            }
        }
    }
    por("Dropbox", casa.join("Dropbox"));
    // Google Drive para computador: uma unidade com "Meu Drive" / "My Drive"
    for l in b'D'..=b'Z' {
        for nome in ["My Drive", "Meu Drive", "Mi unidad", "Mon Drive", "Meine Ablage", "Il mio Drive"] {
            por("Google Drive", PathBuf::from(format!("{}:\\{nome}", l as char)));
        }
    }
    por("Google Drive", casa.join("Google Drive"));
    v
}
fn computador() -> String {
    let n = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "PC".into());
    let s: String = n.chars().filter(|c| c.is_alphanumeric() || *c == '-' || *c == '_').collect();
    if s.is_empty() {
        "PC".into()
    } else {
        s
    }
}
fn pasta_do_perfil(raiz: &str) -> PathBuf {
    let perfil = dados::perfil_atual();
    Path::new(raiz).join("WacOS Safari").join(dados::nome_seguro(if perfil.is_empty() { "Personal" } else { &perfil }))
}

// ------------------------------------------------------------------ a frase (cifrada com o DPAPI neste PC)
fn arquivo_frase() -> PathBuf {
    dados::pasta_do_perfil().join("sync_frase.dat")
}
pub fn frase() -> String {
    std::fs::read(arquivo_frase()).ok().and_then(|b| senhas::dpapi_abrir(&b)).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default()
}
pub fn guardar_frase(f: &str) {
    if f.is_empty() {
        let _ = std::fs::remove_file(arquivo_frase());
    } else if let Some(c) = senhas::dpapi_cifrar(f.as_bytes()) {
        let _ = std::fs::write(arquivo_frase(), c);
    }
}

// ------------------------------------------------------------------ AES-256-GCM com a chave da frase
fn ok(s: comum::windows::Win32::Foundation::NTSTATUS) -> Option<()> {
    (s.0 >= 0).then_some(())
}
fn chave_da_frase(frase: &str, sal: &[u8]) -> Option<[u8; 32]> {
    unsafe {
        let mut prf = BCRYPT_ALG_HANDLE::default();
        ok(BCryptOpenAlgorithmProvider(&mut prf, BCRYPT_SHA256_ALGORITHM, PCWSTR::null(), BCRYPT_ALG_HANDLE_HMAC_FLAG))?;
        let mut k = [0u8; 32];
        let r = BCryptDeriveKeyPBKDF2(prf, Some(frase.as_bytes()), Some(sal), 200_000, &mut k, 0);
        let _ = BCryptCloseAlgorithmProvider(prf, 0);
        ok(r)?;
        Some(k)
    }
}
/// cifra (ou abre, `abrir`) com AES-GCM: devolve o texto e a marca (tag) de 16 bytes
fn gcm(chave: &[u8; 32], nonce: &[u8; 12], dados_: &[u8], tag: &mut [u8; 16], abrir: bool) -> Option<Vec<u8>> {
    unsafe {
        let mut alg = BCRYPT_ALG_HANDLE::default();
        ok(BCryptOpenAlgorithmProvider(&mut alg, BCRYPT_AES_ALGORITHM, PCWSTR::null(), BCRYPT_OPEN_ALGORITHM_PROVIDER_FLAGS(0)))?;
        let modo: Vec<u8> = "ChainingModeGCM\0".encode_utf16().flat_map(|c| c.to_le_bytes()).collect();
        let saida = (|| {
            ok(BCryptSetProperty(BCRYPT_HANDLE(alg.0), BCRYPT_CHAINING_MODE, &modo, 0))?;
            let mut k = BCRYPT_KEY_HANDLE::default();
            ok(BCryptGenerateSymmetricKey(alg, &mut k, None, chave, 0))?;
            let mut n = *nonce;
            let info = BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO {
                cbSize: std::mem::size_of::<BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO>() as u32,
                dwInfoVersion: 1,
                pbNonce: n.as_mut_ptr(),
                cbNonce: 12,
                pbTag: tag.as_mut_ptr(),
                cbTag: 16,
                ..Default::default()
            };
            let mut out = vec![0u8; dados_.len()];
            let mut feito = 0u32;
            let r = if abrir {
                BCryptDecrypt(k, Some(dados_), Some(&info as *const _ as *const _), None, Some(&mut out), &mut feito, BCRYPT_FLAGS(0))
            } else {
                BCryptEncrypt(k, Some(dados_), Some(&info as *const _ as *const _), None, Some(&mut out), &mut feito, BCRYPT_FLAGS(0))
            };
            let _ = BCryptDestroyKey(k);
            ok(r)?;
            out.truncate(feito as usize);
            Some(out)
        })();
        let _ = BCryptCloseAlgorithmProvider(alg, 0);
        saida
    }
}
fn aleatorio<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    unsafe {
        let _ = BCryptGenRandom(None, &mut b, BCRYPT_USE_SYSTEM_PREFERRED_RNG);
    }
    b
}
/// base64(sal 16 | nonce 12 | tag 16 | texto cifrado)
pub fn cifrar_senhas(v: &[Senha], frase: &str) -> Option<String> {
    let sal = aleatorio::<16>();
    let nonce = aleatorio::<12>();
    let k = chave_da_frase(frase, &sal)?;
    let mut tag = [0u8; 16];
    let c = gcm(&k, &nonce, senhas::para_json(v).to_string().as_bytes(), &mut tag, false)?;
    let mut tudo = Vec::with_capacity(44 + c.len());
    tudo.extend_from_slice(&sal);
    tudo.extend_from_slice(&nonce);
    tudo.extend_from_slice(&tag);
    tudo.extend_from_slice(&c);
    Some(base64_cod(&tudo))
}
pub fn abrir_senhas(b64: &str, frase: &str) -> Option<Vec<Senha>> {
    let b = crate::webapp::base64(b64)?;
    if b.len() < 44 {
        return None;
    }
    let sal = &b[..16];
    let nonce: [u8; 12] = b[16..28].try_into().ok()?;
    let mut tag: [u8; 16] = b[28..44].try_into().ok()?;
    let k = chave_da_frase(frase, sal)?;
    let txt = gcm(&k, &nonce, &b[44..], &mut tag, true)?;
    serde_json::from_slice::<Value>(&txt).ok().map(|j| senhas::de_json(&j))
}
fn base64_cod(b: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut o = String::with_capacity(b.len() * 4 / 3 + 4);
    for c in b.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            if i <= c.len() {
                o.push(T[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                o.push('=');
            }
        }
    }
    o
}

// ------------------------------------------------------------------ ler, juntar, gravar
/// o que veio dos outros PCs (lido numa thread; a junção é na janela)
#[derive(Default)]
pub struct Lidos {
    pub favoritos: Vec<Link>,
    pub leitura: Vec<Link>,
    pub historico: Vec<Link>,
    /// (computador, abas: título e endereço)
    pub abas: Vec<(String, Vec<(String, String)>)>,
    pub senhas: Vec<Senha>,
    /// algum arquivo tinha senhas que a frase daqui não abre
    pub frase_errada: bool,
}
fn links(j: &Value, k: &str) -> Vec<Link> {
    let txt = |x: &Value, k: &str| x.get(k).and_then(|v| v.as_str()).unwrap_or_default().to_string();
    j.get(k)
        .and_then(|v| v.as_array())
        .map(|v| v.iter().map(|x| Link { titulo: txt(x, "titulo"), url: txt(x, "url"), pasta: txt(x, "pasta"), quando: x.get("quando").and_then(|v| v.as_i64()).unwrap_or(0), lido: x.get("lido").and_then(|v| v.as_bool()).unwrap_or(false), ..Default::default() }).filter(|l| l.url.starts_with("http")).collect())
        .unwrap_or_default()
}
/// lê os arquivos dos outros PCs (roda numa thread: a pasta pode ser lenta)
fn ler_outros(raiz: &str, frase: &str, com_senhas: bool) -> Lidos {
    let mut l = Lidos::default();
    let eu = format!("{}.json", computador());
    let Ok(rd) = std::fs::read_dir(pasta_do_perfil(raiz)) else { return l };
    for e in rd.flatten() {
        let nome = e.file_name().to_string_lossy().into_owned();
        if !nome.ends_with(".json") || nome.eq_ignore_ascii_case(&eu) {
            continue;
        }
        let Some(j) = std::fs::read(e.path()).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()) else { continue };
        l.favoritos.extend(links(&j, "favoritos"));
        l.leitura.extend(links(&j, "leitura"));
        l.historico.extend(links(&j, "historico"));
        let abas: Vec<(String, String)> = links(&j, "abas").into_iter().map(|x| (x.titulo, x.url)).collect();
        if !abas.is_empty() {
            l.abas.push((j.get("computador").and_then(|v| v.as_str()).unwrap_or(&nome).to_string(), abas));
        }
        if com_senhas {
            if let Some(b) = j.get("senhas").and_then(|v| v.as_str()) {
                match abrir_senhas(b, frase) {
                    Some(v) => l.senhas.extend(v),
                    None => l.frase_errada = true,
                }
            }
        }
    }
    l
}

/// sincroniza: lê numa thread e a janela junta e grava (Ev::SincronizadoPasta). `avisar`: mostra o resultado
pub fn sincronizar(avisar: bool) {
    let raiz = a().ajustes.sync_pasta.clone();
    if raiz.is_empty() || a().privado || !a().app_web.is_empty() || !Path::new(&raiz).is_dir() {
        return;
    }
    let com_senhas = a().ajustes.sync_senhas;
    let fr = if com_senhas { frase() } else { String::new() };
    let h = a().hwnd.0 as isize;
    std::thread::spawn(move || {
        let l = ler_outros(&raiz, &fr, com_senhas && !fr.is_empty());
        crate::web::postar_em(HWND(h as *mut _), crate::web::Ev::SincronizadoPasta(Box::new(l), avisar));
    });
}

/// as abas de outros PCs (Histórico > Abas de Outros Computadores)
static ABAS_REMOTAS: comum::Global<Vec<(String, Vec<(String, String)>)>> = comum::Global::new(Vec::new());
pub fn abas_remotas() -> Vec<(String, Vec<(String, String)>)> {
    ABAS_REMOTAS.get().clone()
}

/// junta o que veio (na janela) e grava o arquivo deste PC
pub fn juntar(l: &Lidos, avisar: bool) {
    let mut n = 0usize;
    // favoritos e Lista de Leitura: pelo endereço (os que já tem não mudam; nada sai)
    let mut favs = dados::favoritos();
    for f in &l.favoritos {
        if !favs.iter().any(|x| x.url == f.url) {
            favs.push(Link { titulo: f.titulo.clone(), url: f.url.clone(), pasta: f.pasta.clone(), ..Default::default() });
            n += 1;
        }
    }
    dados::salvar_favoritos(&favs);
    a().favoritos = favs;
    let mut leit = dados::leitura();
    for f in &l.leitura {
        if !leit.iter().any(|x| x.url == f.url) {
            leit.push(Link { titulo: f.titulo.clone(), url: f.url.clone(), quando: f.quando, lido: f.lido, ..Default::default() });
            n += 1;
        }
    }
    dados::salvar_leitura(&leit);
    a().leitura = leit;
    // histórico: pela visita (data e endereço)
    if !l.historico.is_empty() {
        n += dados::juntar_historico(&l.historico);
        a().historico = dados::historico();
    }
    // senhas: pelo id (ou site e usuário); fica a mudança mais nova; as apagadas aqui não voltam
    if !l.senhas.is_empty() {
        let apagadas = dados::senhas_apagadas();
        let mut v = senhas::todas();
        let mut mudou = false;
        for s in &l.senhas {
            if apagadas.contains(&s.id) {
                continue;
            }
            match v.iter_mut().find(|x| x.id == s.id || (x.site == s.site && x.usuario == s.usuario)) {
                Some(x) if s.mudado > x.mudado => {
                    x.senha = s.senha.clone();
                    x.mudado = s.mudado;
                    mudou = true;
                }
                Some(_) => {}
                None => {
                    v.push(s.clone());
                    mudou = true;
                    n += 1;
                }
            }
        }
        if mudou {
            senhas::gravar(&v);
        }
    }
    *ABAS_REMOTAS.get() = l.abas.clone();
    gravar_este_pc();
    a().aviso_sync = format!("{} {}", t("Last synced:"), crate::ui::hora_agora());
    crate::reconstruir_menu();
    crate::invalidar();
    if avisar && l.frase_errada {
        comum::app2d::message_box(&t("Some passwords couldn't be opened: the passphrase on this computer is different from the one on the other computer."), "Safari", comum::windows::Win32::UI::WindowsAndMessaging::MB_OK | comum::windows::Win32::UI::WindowsAndMessaging::MB_ICONWARNING);
    }
    let _ = n;
}

/// grava o arquivo deste PC (ao sincronizar e ao fechar a janela)
pub fn gravar_este_pc() {
    let raiz = a().ajustes.sync_pasta.clone();
    if raiz.is_empty() || a().privado || !a().app_web.is_empty() || !Path::new(&raiz).is_dir() {
        return;
    }
    let p = pasta_do_perfil(&raiz);
    if std::fs::create_dir_all(&p).is_err() {
        return;
    }
    let lk = |v: &[Link]| Value::Array(v.iter().map(|x| json!({ "titulo": x.titulo, "url": x.url, "pasta": x.pasta, "quando": x.quando, "lido": x.lido })).collect());
    let hist: Vec<Link> = dados::historico().into_iter().take(3000).collect();
    let abas: Vec<Value> = a().abas.iter().filter(|x| !x.inicio && x.url.starts_with("http")).map(|x| json!({ "titulo": x.titulo, "url": x.url })).collect();
    let mut j = json!({
        "versao": 1,
        "computador": computador(),
        "quando": dados::agora(),
        "favoritos": lk(&dados::favoritos()),
        "leitura": lk(&dados::leitura()),
        "historico": lk(&hist),
        "abas": abas,
    });
    if a().ajustes.sync_senhas {
        let fr = frase();
        if !fr.is_empty() {
            if let Some(c) = cifrar_senhas(&senhas::todas(), &fr) {
                j["senhas"] = Value::String(c);
            }
        }
    }
    let f = p.join(format!("{}.json", computador()));
    let tmp = f.with_extension("tmp");
    if std::fs::write(&tmp, j.to_string()).is_ok() {
        let _ = std::fs::rename(&tmp, &f);
    }
}

#[cfg(test)]
mod testes {
    use super::*;
    #[test]
    fn base64_volta() {
        for s in [&b""[..], b"a", b"ab", b"abc", b"abcd", b"\x00\xff\x10senha"] {
            assert_eq!(crate::webapp::base64(&base64_cod(s)).unwrap(), s);
        }
    }
    #[test]
    fn senhas_cifradas() {
        let v = vec![Senha { id: "1".into(), site: "exemplo.com".into(), usuario: "eu".into(), senha: "s3gr3d0".into(), mudado: 5 }];
        let c = cifrar_senhas(&v, "frase longa").unwrap();
        assert_eq!(abrir_senhas(&c, "frase longa").unwrap(), v);
        assert!(abrir_senhas(&c, "outra frase").is_none());
    }
}
