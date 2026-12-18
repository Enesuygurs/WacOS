//! Arquivo > Adicionar ao Dock: o site vira um app (como no Safari 17). Um atalho no menu Iniciar ("Safari Web Apps")
//! abre o Safari com `--app <endereço>`: uma janela só do site, sem barra de abas nem campo de endereço. O ícone vem do
//! manifesto do site (o maior), do apple-touch-icon ou do favicon; o atalho tem um AppUserModelID próprio, que a janela
//! do app também usa, para o Dock do WacOS juntar a janela aberta com o ícone fixado. O Shell fixa pelo mesmo caminho
//! de um programa solto no Dock (apps::pin_path), pedido pela mensagem 'DOCK'.

use std::path::PathBuf;

use comum::app2d::*;
use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Imaging::*;
use comum::windows::Win32::Storage::EnhancedStorage::PKEY_AppUserModel_ID;
use comum::windows::Win32::System::Com::StructuredStorage::{PropVariantChangeType, PVCHF_DEFAULT};
use comum::windows::Win32::System::Com::*;
use comum::windows::Win32::System::DataExchange::COPYDATASTRUCT;
use comum::windows::Win32::System::Variant::VT_LPWSTR;
use comum::windows::Win32::UI::Shell::PropertiesSystem::*;
use comum::windows::Win32::UI::Shell::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;
use serde_json::Value;

use crate::texto::t;
use crate::{a, dados};

/// o AppUserModelID do app de um endereço (o mesmo no atalho e na janela)
pub fn aumid_de(url: &str) -> String {
    let mut h: u32 = 0x811c_9dc5;
    for b in url.bytes() {
        h = (h ^ b as u32).wrapping_mul(0x0100_0193);
    }
    format!("WacOS.Safari.WebApp.{h:08x}")
}

/// a janela do app: o Dock reconhece pelo AppUserModelID (o do atalho fixado)
pub fn marcar_janela(h: HWND, url: &str) {
    let id = aumid_de(url);
    unsafe {
        let _ = SetCurrentProcessExplicitAppUserModelID(pc(&wz(&id)));
        if let Ok(ps) = SHGetPropertyStoreForWindow::<_, IPropertyStore>(h) {
            if let Some(v) = valor_texto(&id) {
                let _ = ps.SetValue(&PKEY_AppUserModel_ID, &v);
                let _ = ps.Commit();
            }
        }
    }
}
/// PROPVARIANT de texto (VT_LPWSTR, o tipo que o System.AppUserModel.ID pede)
fn valor_texto(s: &str) -> Option<PROPVARIANT> {
    let src = PROPVARIANT::from(s);
    let mut dst = PROPVARIANT::default();
    unsafe { PropVariantChangeType(&mut dst, &src, PVCHF_DEFAULT, VT_LPWSTR).ok()? };
    Some(dst)
}

/// o maior ícone do site, lido pela própria página (o manifesto, os <link rel=icon>, o /favicon.ico), e o nome
const ICONE_JS: &str = r#"(async()=>{const abs=u=>{try{return new URL(u,location.href).href}catch(e){return''}};const c=[];let nome='';
try{const m=document.querySelector('link[rel="manifest"]');if(m){const j=await(await fetch(abs(m.getAttribute('href')),{credentials:'include'})).json();nome=j.short_name||j.name||'';
for(const i of(j.icons||[])){const s=parseInt(String(i.sizes||'0').split('x')[0])||0;if(!/svg/i.test(i.type||'')&&!/\.svg/i.test(i.src||''))c.push([s,abs(i.src)])}}}catch(e){}
for(const l of document.querySelectorAll('link[rel~="apple-touch-icon"],link[rel~="icon"]')){const s=parseInt(String(l.getAttribute('sizes')||'0').split('x')[0])||(/apple/.test(l.rel)?180:16);if(!/\.svg/i.test(l.href))c.push([s,l.href])}
c.push([16,abs('/favicon.ico')]);c.sort((x,y)=>y[0]-x[0]);let icone='';
for(const[s,u]of c){try{const r=await fetch(u);if(!r.ok)continue;const b=await r.blob();if(b.size<64||/svg/.test(b.type))continue;icone=await new Promise(ok=>{const f=new FileReader();f.onload=()=>ok(f.result);f.readAsDataURL(b)});break}catch(e){}}
return JSON.stringify({nome:nome||document.title||'',icone:icone})})()"#;

/// Arquivo > Adicionar ao Dock
pub fn adicionar() {
    let tb = a().cur();
    if tb.inicio || !tb.url.starts_with("http") || a().privado {
        return;
    }
    let Some(wv) = tb.wv.clone() else { return };
    let (url, titulo, favicon) = (tb.url.clone(), tb.titulo.clone(), tb.icone.clone());
    let pedido = serde_json::json!({ "expression": ICONE_JS, "awaitPromise": true, "returnByValue": true }).to_string();
    crate::web::cdp_resposta(&wv, "Runtime.evaluate", &pedido, move |r| {
        let v: Value = serde_json::from_str(&r).unwrap_or_default();
        let dentro = v.pointer("/result/value").and_then(|x| x.as_str()).and_then(|s| serde_json::from_str::<Value>(s).ok()).unwrap_or_default();
        let nome = dentro.get("nome").and_then(|x| x.as_str()).filter(|s| !s.trim().is_empty()).map(str::to_string).unwrap_or(if titulo.is_empty() { dados::dominio(&url) } else { titulo });
        let icone = dentro.get("icone").and_then(|x| x.as_str()).and_then(|d| d.split_once(";base64,")).and_then(|(_, b)| base64(b));
        criar(&url, nome.trim(), icone.or(favicon));
    });
}

fn criar(url: &str, nome: &str, icone: Option<Vec<u8>>) {
    let nome: String = nome.chars().map(|c| if r#"\/:*?"<>|"#.contains(c) || c.is_control() { ' ' } else { c }).collect::<String>().trim().chars().take(60).collect();
    let nome = if nome.is_empty() { dados::dominio(url) } else { nome };
    let q = t("Add “%” to the Dock? It opens in its own window, without the tab bar.").replace('%', &nome);
    if message_box(&q, "Safari", MB_OKCANCEL | MB_ICONQUESTION) != IDOK {
        return;
    }
    let id = aumid_de(url);
    let pasta_icones = dados::pasta().join("WebApps");
    let _ = std::fs::create_dir_all(&pasta_icones);
    let ico = pasta_icones.join(format!("{id}.ico"));
    let tem_icone = icone.and_then(|b| icone_256(&b)).map(|px| std::fs::write(&ico, ico_de(&px)).is_ok()).unwrap_or(false);
    let Some(menu) = pasta_menu() else { return };
    let lnk = menu.join(format!("{nome}.lnk"));
    let exe = std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    let perfil = if a().perfil != "Personal" { format!(" --perfil \"{}\"", a().perfil) } else { String::new() };
    let args = format!("--app \"{url}\"{perfil}");
    let icone_lnk = if tem_icone { ico.to_string_lossy().into_owned() } else { exe.clone() };
    if !atalho(&lnk, &exe, &args, &icone_lnk, &nome, &id) {
        message_box(&t("The app couldn't be created."), "Safari", MB_OK | MB_ICONWARNING);
        return;
    }
    if !pedir_ao_dock(&lnk.to_string_lossy()) {
        // o Shell não está aberto: o app fica no menu Iniciar (e no Launchpad)
        message_box(&t("The app was added to the Start menu. Open the WacOS Shell to see it in the Dock."), "Safari", MB_OK | MB_ICONINFORMATION);
    }
}

/// Menu Iniciar\Programas\Safari Web Apps (o Launchpad mostra também)
fn pasta_menu() -> Option<PathBuf> {
    let base = std::env::var_os("APPDATA").map(PathBuf::from)?;
    let p = base.join("Microsoft").join("Windows").join("Start Menu").join("Programs").join("Safari Web Apps");
    std::fs::create_dir_all(&p).ok()?;
    Some(p)
}

fn atalho(lnk: &PathBuf, exe: &str, args: &str, icone: &str, nome: &str, id: &str) -> bool {
    unsafe {
        let Ok(sl) = CoCreateInstance::<_, IShellLinkW>(&ShellLink, None, CLSCTX_INPROC_SERVER) else { return false };
        let _ = sl.SetPath(pc(&wz(exe)));
        let _ = sl.SetArguments(pc(&wz(args)));
        let _ = sl.SetIconLocation(pc(&wz(icone)), 0);
        let _ = sl.SetDescription(pc(&wz(nome)));
        if let (Ok(ps), Some(v)) = (sl.cast::<IPropertyStore>(), valor_texto(id)) {
            let _ = ps.SetValue(&PKEY_AppUserModel_ID, &v);
            let _ = ps.Commit();
        }
        let Ok(pf) = sl.cast::<IPersistFile>() else { return false };
        pf.Save(pc(&wz(&lnk.to_string_lossy())), TRUE).is_ok()
    }
}

/// pede ao Shell do WacOS para fixar o atalho no Dock ('DOCK', só aceito de um app da pasta do WacOS)
fn pedir_ao_dock(lnk: &str) -> bool {
    unsafe {
        let sh = FindWindowExW(HWND_MESSAGE, None, w!("ShellMensagens"), PCWSTR::null()).ok().filter(|h| !h.0.is_null());
        let Some(sh) = sh else { return false };
        let txt = wz(lnk);
        let cd = COPYDATASTRUCT { dwData: 0x4B43_4F44, cbData: (txt.len() * 2) as u32, lpData: txt.as_ptr() as *mut _ };
        let mut r = 0usize;
        SendMessageTimeoutW(sh, WM_COPYDATA, WPARAM(a().hwnd.0 as usize), LPARAM(&cd as *const _ as isize), SMTO_ABORTIFHUNG, 3000, Some(&mut r)).0 != 0 && r != 0
    }
}

// ------------------------------------------------------------------ o ícone
pub(crate) fn base64(s: &str) -> Option<Vec<u8>> {
    let val = |c: u8| -> Option<u32> {
        Some(match c {
            b'A'..=b'Z' => (c - b'A') as u32,
            b'a'..=b'z' => (c - b'a' + 26) as u32,
            b'0'..=b'9' => (c - b'0' + 52) as u32,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => return None,
        })
    };
    let limpo: Vec<u8> = s.bytes().filter(|c| !c.is_ascii_whitespace() && *c != b'=').collect();
    let mut out = Vec::with_capacity(limpo.len() * 3 / 4);
    for bloco in limpo.chunks(4) {
        let mut n = 0u32;
        for (i, c) in bloco.iter().enumerate() {
            n |= val(*c)? << (18 - 6 * i);
        }
        let bytes = [(n >> 16) as u8, (n >> 8) as u8, n as u8];
        out.extend_from_slice(&bytes[..bloco.len().saturating_sub(1)]);
    }
    Some(out)
}
/// qualquer imagem que o WIC abre (PNG, ICO, JPEG, GIF, WebP) em 256×256 BGRA (alfa normal), centrada
fn icone_256(b: &[u8]) -> Option<Vec<u8>> {
    unsafe {
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let st = wic.CreateStream().ok()?;
        st.InitializeFromMemory(b).ok()?;
        let dec = wic.CreateDecoderFromStream(&st, std::ptr::null(), WICDecodeMetadataCacheOnLoad).ok()?;
        // ICO com vários tamanhos: o maior quadro
        let n = dec.GetFrameCount().ok()?.max(1);
        let mut melhor = (0u32, 0u32);
        for i in 0..n {
            if let Ok(f) = dec.GetFrame(i) {
                let (mut w, mut h) = (0u32, 0u32);
                if f.GetSize(&mut w, &mut h).is_ok() && w > melhor.1 {
                    melhor = (i, w);
                }
            }
        }
        let fr = dec.GetFrame(melhor.0).ok()?;
        let (mut iw, mut ih) = (0u32, 0u32);
        fr.GetSize(&mut iw, &mut ih).ok()?;
        if iw == 0 || ih == 0 {
            return None;
        }
        let k = 256.0 / iw.max(ih) as f32;
        let (sw, sh) = (((iw as f32 * k).round() as u32).clamp(1, 256), ((ih as f32 * k).round() as u32).clamp(1, 256));
        let scl = wic.CreateBitmapScaler().ok()?;
        scl.Initialize(&fr, sw, sh, WICBitmapInterpolationModeHighQualityCubic).ok()?;
        let cv = wic.CreateFormatConverter().ok()?;
        cv.Initialize(&scl, &GUID_WICPixelFormat32bppBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).ok()?;
        let mut img = vec![0u8; (sw * sh * 4) as usize];
        cv.CopyPixels(std::ptr::null(), sw * 4, &mut img).ok()?;
        let mut px = vec![0u8; 256 * 256 * 4];
        let (ox, oy) = ((256 - sw) / 2, (256 - sh) / 2);
        for y in 0..sh {
            let de = (y * sw * 4) as usize;
            let para = (((oy + y) * 256 + ox) * 4) as usize;
            px[para..para + (sw * 4) as usize].copy_from_slice(&img[de..de + (sw * 4) as usize]);
        }
        Some(px)
    }
}
/// .ico de um quadro 256×256 de 32 bits (DIB de baixo para cima e a máscara AND)
fn ico_de(px: &[u8]) -> Vec<u8> {
    let (w, h) = (256u32, 256u32);
    let mascara = (w / 8 * h) as usize;
    let tam = 40 + px.len() + mascara;
    let mut o = Vec::with_capacity(6 + 16 + tam);
    o.extend_from_slice(&[0, 0, 1, 0, 1, 0]);
    o.extend_from_slice(&[0, 0, 0, 0, 1, 0, 32, 0]);
    o.extend_from_slice(&(tam as u32).to_le_bytes());
    o.extend_from_slice(&22u32.to_le_bytes());
    // BITMAPINFOHEADER: a altura conta a máscara (2×)
    o.extend_from_slice(&40u32.to_le_bytes());
    o.extend_from_slice(&(w as i32).to_le_bytes());
    o.extend_from_slice(&((h * 2) as i32).to_le_bytes());
    o.extend_from_slice(&1u16.to_le_bytes());
    o.extend_from_slice(&32u16.to_le_bytes());
    o.extend_from_slice(&[0u8; 24]);
    for y in (0..h).rev() {
        let i = (y * w * 4) as usize;
        o.extend_from_slice(&px[i..i + (w * 4) as usize]);
    }
    o.extend(std::iter::repeat(0u8).take(mascara));
    o
}

#[cfg(test)]
mod testes {
    #[test]
    fn base64() {
        assert_eq!(super::base64("aGVsbG8=").unwrap(), b"hello");
        assert_eq!(super::base64("aGk").unwrap(), b"hi");
        assert_eq!(super::ico_de(&vec![0u8; 256 * 256 * 4]).len(), 6 + 16 + 40 + 256 * 256 * 4 + 256 * 256 / 8);
    }
}
