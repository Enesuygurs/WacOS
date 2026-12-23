//! No Windows 10 o vidro às vezes morre: depois de ligar o PC os painéis ficam de uma cor só até o Shell reabrir, porque
//! o fundo pedido ao Windows (HostBackdropBrush) para de chegar e nenhuma chamada devolve erro. Aqui o vidro é medido na
//! tela: uma janelinha cinza no canto e, em cima de metade dela, um pedaço de vidro criado junto com os painéis. Se o
//! cinza aparece e o vidro sai preto, o Shell reabre sozinho. Só que o vidro que morre é o que está na tela naquela hora
//! (o Dock e os widgets); o que estava escondido, como este de prova, continua bom. Por isso o Dock também é medido: se
//! ele tem a cor da tinta sobre o preto e uma luz posta atrás não muda nada, os dois ganham janelas novas. Mede logo depois de abrir, quando os monitores mudam e na
//! volta da suspensão ou do bloqueio; nunca com um jogo ou vídeo em tela cheia.

use std::sync::atomic::{AtomicU32, Ordering};

use comum::windows::core::*;
use comum::windows::Foundation::Numerics::Vector2;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Dwm::*;
use comum::windows::Win32::Graphics::Gdi::*;
use comum::windows::Win32::System::SystemInformation::GetTickCount;
use comum::windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::windows::UI::Composition::Desktop::DesktopWindowTarget;
use comum::Global;

use crate::{apps, backdrop, dock, log, principal};

/// a cor da janelinha de baixo: discreta, mas longe do preto
const CINZA: u8 = 96;
const LADO: i32 = 8;
/// quantas vezes o Shell reabre por causa do vidro; a conta passa para o Shell novo pelo ambiente
const LIMITE: u32 = 2;
const CONTA: &str = "WACOS_VIDRO_REABERTO";
/// segundos depois de abrir, e depois de uma mudança de monitores ou da volta da suspensão
const DEPOIS_DE_ABRIR: [u32; 4] = [3, 12, 30, 60];
const DEPOIS_DE_MUDAR: [u32; 3] = [2, 6, 15];
/// com outra janela por cima do canto, tenta de novo daqui a uns segundos, mas não para sempre
const COBERTO_ESPERA: u32 = 5;
const COBERTO_VEZES: u32 = 24;
/// quantas vezes o Dock e os widgets ganham janelas novas antes de o Shell reabrir
const REFAZ_VEZES: u32 = 3;

#[derive(Default)]
struct Vigia {
    base: HWND,
    vidro: HWND,
    alvo: Option<DesktopWindowTarget>,
    marcadas: Vec<u32>,
    telas: (i32, i32, i32, i32, i32),
    ultimo: u32,
    mortas: u32,
    cobertas: u32,
    /// o Dock com a cor de vidro morto: os pontos da medida e o que havia neles antes da luz
    dock: Option<([POINT; 3], [[u8; 3]; 3])>,
    dock_coberto: u32,
    refeitas: u32,
}
static V: Global<Option<Vigia>> = Global::new(None);
/// segundos contados pelo tique da interface
static AGORA: AtomicU32 = AtomicU32::new(0);

#[derive(Debug, PartialEq, Clone, Copy)]
enum Medida {
    Vivo,
    Morto,
    /// outra janela está por cima: não dá para saber
    Coberto,
}
fn julga(base: (u8, u8, u8), vidro: (u8, u8, u8)) -> Medida {
    let perto = |v: u8| v.abs_diff(CINZA) <= 6;
    if !(perto(base.0) && perto(base.1) && perto(base.2)) {
        Medida::Coberto
    } else if vidro.0.max(vidro.1).max(vidro.2) <= 8 {
        Medida::Morto
    } else {
        Medida::Vivo
    }
}
/// a cor da tinta sobre o preto, igual nos três pontos: ou o vidro morreu ou atrás dele está tudo preto
fn suspeito(lido: &[[u8; 3]; 3], morto: [u8; 3]) -> bool {
    lido.iter().all(|p| p.iter().zip(morto).all(|(a, b)| a.abs_diff(b) <= 4))
}
/// a luz atrás do Dock não mudou nenhum dos pontos: o vidro não recebe o fundo
fn sem_luz(antes: &[[u8; 3]; 3], depois: &[[u8; 3]; 3]) -> bool {
    antes.iter().flatten().zip(depois.iter().flatten()).all(|(a, b)| a.abs_diff(*b) < 6)
}
fn le_pontos(p: &[POINT; 3]) -> [[u8; 3]; 3] {
    unsafe {
        let dc = GetDC(None);
        let r = p.map(|p| {
            let c = GetPixel(dc, p.x, p.y).0.to_le_bytes();
            [c[0], c[1], c[2]]
        });
        ReleaseDC(None, dc);
        r
    }
}
/// os pontos ficam na borda do Dock, onde os ícones não chegam, e a luz logo atrás dele, sem passar dos cantos redondos
fn mede_dock(v: &mut Vigia) {
    let Some((back, r, morto)) = dock::vidro_a_medir() else { return };
    let k = crate::ui::scale(back);
    let px = |x: f32| (x * k).round() as i32;
    let deitado = r.right - r.left >= r.bottom - r.top;
    let comprido = if deitado { r.right - r.left } else { r.bottom - r.top };
    let luz = px(150.0).min(comprido - px(28.0));
    if luz < px(60.0) {
        return;
    }
    let pontos = [0.3f32, 0.5, 0.7].map(|f| {
        let a = px(14.0) + (luz as f32 * f) as i32;
        if deitado {
            POINT { x: r.left + a, y: r.top + px(5.0) }
        } else {
            POINT { x: r.left + px(5.0), y: r.top + a }
        }
    });
    let lido = le_pontos(&pontos);
    if !suspeito(&lido, morto) {
        // só um pedaço com a cor de morto: um ícone ampliado ou um menu cobre o resto; mede de novo daqui a pouco
        if lido.iter().any(|p| suspeito(&[*p; 3], morto)) && v.dock_coberto < COBERTO_VEZES {
            v.dock_coberto += 1;
            v.marcadas.push(AGORA.load(Ordering::Relaxed) + 1 + COBERTO_ESPERA);
        }
        return;
    }
    v.dock = Some((pontos, lido));
    let (x, y, w, h) = if deitado { (r.left + px(14.0), r.top + 2, luz, r.bottom - r.top - 4) } else { (r.left + 2, r.top + px(14.0), r.right - r.left - 4, luz) };
    unsafe {
        let _ = SetWindowPos(v.base, back, x, y, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        SetTimer(v.base, 3, 450, None);
    }
}
fn confirma_dock() {
    let Some(v) = V.get().as_mut() else { return };
    let Some((pontos, antes)) = v.dock.take() else { return };
    let depois = le_pontos(&pontos);
    unsafe {
        let _ = ShowWindow(v.base, SW_HIDE);
    }
    if !sem_luz(&antes, &depois) {
        return;
    }
    let logo = AGORA.load(Ordering::Relaxed) + 2;
    if v.refeitas < REFAZ_VEZES {
        v.refeitas += 1;
        log!("vidro: o Dock e os widgets pararam de receber o fundo; refazendo as janelas deles ({})", v.refeitas);
        dock::refaz_vidro();
        crate::widgets::refaz_vidro();
        v.marcadas.push(logo); // confere se voltou
    } else {
        reabre(v);
    }
}
fn telas() -> (i32, i32, i32, i32, i32) {
    unsafe {
        (
            GetSystemMetrics(SM_CMONITORS),
            GetSystemMetrics(SM_CXSCREEN),
            GetSystemMetrics(SM_CYSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN),
            GetSystemMetrics(SM_CYVIRTUALSCREEN),
        )
    }
}
fn reaberto() -> u32 {
    std::env::var(CONTA).ok().and_then(|v| v.parse().ok()).unwrap_or(0)
}
unsafe extern "system" fn proc_(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    match m {
        WM_TIMER => {
            let _ = KillTimer(h, w_.0);
            match w_.0 {
                1 => poe_vidro(),
                2 => mede(),
                _ => confirma_dock(),
            }
            LRESULT(0)
        }
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        _ => DefWindowProcW(h, m, w_, l),
    }
}
/// cria o vidro de prova junto com os painéis, para ele ter o mesmo destino que eles
pub fn create(hi: HINSTANCE) {
    if crate::shell::foto() {
        return;
    }
    unsafe {
        let classe = |nome: PCWSTR, cor: Option<u8>| {
            let c = WNDCLASSW {
                lpfnWndProc: Some(proc_),
                hInstance: hi,
                lpszClassName: nome,
                hbrBackground: cor.map(|c| CreateSolidBrush(COLORREF(u32::from_le_bytes([c, c, c, 0])))).unwrap_or_default(),
                ..Default::default()
            };
            RegisterClassW(&c);
        };
        classe(w!("ShellVidroProvaBase"), Some(CINZA));
        classe(w!("ShellVidroProva"), None);
        let ex = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT;
        let Ok(vidro) = CreateWindowExW(ex | WS_EX_NOREDIRECTIONBITMAP, w!("ShellVidroProva"), w!(""), WS_POPUP, 0, 0, LADO, LADO, None, None, hi, None) else { return };
        let on = BOOL(1);
        if DwmSetWindowAttribute(vidro, DWMWINDOWATTRIBUTE(17), &on as *const _ as *const std::ffi::c_void, 4).is_ok() {
            let _ = DestroyWindow(vidro); // Windows 11: o fundo vem por outro caminho e não morre
            return;
        }
        let Ok(base) = CreateWindowExW(ex, w!("ShellVidroProvaBase"), w!(""), WS_POPUP, 0, 0, LADO * 2, LADO, None, None, hi, None) else {
            let _ = DestroyWindow(vidro);
            return;
        };
        let alvo = (|| -> Result<DesktopWindowTarget> {
            let comp = backdrop::compositor().ok_or(Error::from(E_FAIL))?;
            comum::vidro::pede_fundo(vidro);
            let interop: ICompositorDesktopInterop = comp.cast()?;
            let alvo = interop.CreateDesktopWindowTarget(vidro, false)?;
            let v = comp.CreateSpriteVisual()?;
            v.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })?;
            v.SetBrush(&comp.CreateHostBackdropBrush()?)?;
            alvo.SetRoot(&v)?;
            Ok(alvo)
        })();
        let Ok(alvo) = alvo else {
            let _ = DestroyWindow(vidro);
            let _ = DestroyWindow(base);
            return;
        };
        apps::ours().push(base);
        apps::ours().push(vidro);
        *V.get() = Some(Vigia { base, vidro, alvo: Some(alvo), marcadas: DEPOIS_DE_ABRIR.to_vec(), telas: telas(), ultimo: GetTickCount(), mortas: 0, cobertas: 0, dock: None, dock_coberto: 0, refeitas: 0 });
    }
}
/// desbloqueou a sessão: o vidro pode ter morrido enquanto a tela era do Windows
pub fn confere_logo() {
    if let Some(v) = V.get().as_mut() {
        marca(v, AGORA.load(Ordering::Relaxed));
    }
}
fn marca(v: &mut Vigia, agora: u32) {
    v.cobertas = 0;
    v.refeitas = 0;
    v.dock_coberto = 0;
    v.marcadas.extend(DEPOIS_DE_MUDAR.iter().map(|s| agora + s));
}
/// uma vez por segundo, na thread da interface
pub fn tique() {
    let Some(v) = V.get().as_mut() else { return };
    let agora = AGORA.fetch_add(1, Ordering::Relaxed) + 1;
    let t = unsafe { GetTickCount() };
    let parado = t.wrapping_sub(v.ultimo) > 10_000; // o PC dormiu
    v.ultimo = t;
    let telas = telas();
    if parado || telas != v.telas {
        v.telas = telas;
        // causa nova, conta nova: um monitor que acorda tarde não encontra as tentativas já gastas
        std::env::remove_var(CONTA);
        marca(v, agora);
    }
    if !v.marcadas.iter().any(|m| *m <= agora) {
        return;
    }
    if crate::mesa::trocando_shell() {
        return; // o valor Shell do Winlogon está emprestado ao Explorador: reabrir agora o deixaria errado
    }
    // em tela cheia nada aparece por cima nem o Shell reabre: a medida fica para depois
    if backdrop::sem_transparencia() || em_tela_cheia() {
        return;
    }
    v.marcadas.retain(|m| *m > agora);
    unsafe {
        let _ = SetWindowPos(v.base, HWND_TOPMOST, 0, GetSystemMetrics(SM_CYSCREEN) - LADO, LADO * 2, LADO, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        SetTimer(v.base, 1, 100, None);
    }
}
/// o vidro só entra com o cinza já na tela: juntos, ele às vezes ainda mostrava o que estava lá antes
fn poe_vidro() {
    let Some(v) = V.get().as_mut() else { return };
    unsafe {
        let _ = SetWindowPos(v.vidro, HWND_TOPMOST, LADO, GetSystemMetrics(SM_CYSCREEN) - LADO, LADO, LADO, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        SetTimer(v.base, 2, 350, None);
    }
}
fn mede() {
    let Some(v) = V.get().as_mut() else { return };
    let r = unsafe {
        let y = GetSystemMetrics(SM_CYSCREEN) - LADO / 2;
        let dc = GetDC(None);
        let le = |x: i32| {
            let c = GetPixel(dc, x, y).0.to_le_bytes();
            (c[0], c[1], c[2])
        };
        let r = julga(le(LADO / 2), le(LADO + LADO / 2));
        ReleaseDC(None, dc);
        let _ = ShowWindow(v.vidro, SW_HIDE);
        let _ = ShowWindow(v.base, SW_HIDE);
        r
    };
    let logo = AGORA.load(Ordering::Relaxed) + 1;
    match r {
        Medida::Vivo => {
            (v.mortas, v.cobertas) = (0, 0);
            mede_dock(v);
            if logo > DEPOIS_DE_ABRIR[3] {
                std::env::remove_var(CONTA); // um minuto com o vidro bom: se ele morrer outro dia, reabre de novo
            }
        }
        Medida::Coberto => {
            if v.cobertas < COBERTO_VEZES {
                v.cobertas += 1;
                v.marcadas.push(logo + COBERTO_ESPERA);
            }
            mede_dock(v);
        }
        Medida::Morto if v.mortas < 2 => {
            v.mortas += 1;
            v.cobertas = 0;
            v.marcadas.push(logo); // só vale com três medidas seguidas
        }
        Medida::Morto => {
            v.mortas = 0;
            reabre(v);
        }
    }
}
/// um jogo ou vídeo em tela cheia em qualquer monitor, mesmo com o foco num app do outro
fn em_tela_cheia() -> bool {
    principal::tela_cheia() || principal::is_fullscreen(unsafe { GetForegroundWindow() })
}
fn reabre(v: &mut Vigia) {
    // o jogo pode ter aberto no meio da medida
    if crate::mesa::trocando_shell() || em_tela_cheia() {
        v.marcadas.push(AGORA.load(Ordering::Relaxed) + 1 + COBERTO_ESPERA);
        return;
    }
    let n = reaberto();
    if n >= LIMITE {
        log!("vidro: o Windows continua sem mandar o fundo; já reabri {n} vezes e fico assim");
        v.marcadas.clear();
        return;
    }
    log!("vidro: o Windows parou de mandar o fundo (painéis de uma cor só); reabrindo o Shell");
    std::env::set_var(CONTA, (n + 1).to_string());
    principal::pede_reinicio();
}

#[cfg(test)]
mod testes {
    use super::*;
    #[test]
    fn so_o_preto_com_a_base_a_vista_conta_como_morto() {
        let c = (CINZA, CINZA, CINZA);
        assert_eq!(julga(c, (0, 0, 0)), Medida::Morto);
        assert_eq!(julga(c, (90, 92, 95)), Medida::Vivo);
        assert_eq!(julga(c, (30, 30, 30)), Medida::Vivo);
        assert_eq!(julga((0, 0, 0), (0, 0, 0)), Medida::Coberto);
        assert_eq!(julga((255, 255, 255), (0, 0, 0)), Medida::Coberto);
    }
    #[test]
    fn o_dock_so_esta_morto_sem_fundo_e_sem_reagir_a_luz() {
        let morto = [17, 18, 19];
        let preto = [[15, 16, 17]; 3];
        assert!(suspeito(&preto, morto));
        assert!(!suspeito(&[[15, 16, 17], [15, 16, 17], [60, 40, 30]], morto));
        assert!(sem_luz(&preto, &preto));
        assert!(!sem_luz(&preto, &[[15, 16, 17], [40, 41, 42], [15, 16, 17]]));
    }
}
