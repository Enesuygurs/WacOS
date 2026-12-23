//! "Animações líquidas": a dica (tooltip) e o aviso rápido (toast) do rust-glass (widgets/popup.rs `tooltip`,
//! widgets/toast.rs) em vidro de verdade: duas janelas, atrás o vidro real com o shader do rust-glass
//! (backdrop::Camada::Vidro, Material::THICK) e na frente o texto pela GPU, sem foco e sem receber o mouse.
//!   dica: espera 0,45 s parada, aparece em 0,16 s crescendo de 90 % para 100 %, com a presença do vidro subindo;
//!   toast: nasce como uma gota pequena na borda de cima, cresce numa mola (0,46 s, 0,70) até a cápsula com o texto e
//!   volta para a borda depois de 2,6 s (mola 0,30 s, sem quique).
use comum::liquido::{self, Corner, Material, Spring, Tuning, Vidro};
use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Direct2D::*;
use comum::windows::Win32::Graphics::DirectWrite::*;
use comum::windows::Win32::Graphics::Gdi::*;
use comum::windows::Win32::System::LibraryLoader::GetModuleHandleW;
use comum::windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

use crate::{backdrop, liquid, ui};

#[derive(Default)]
struct Bolha {
    back: HWND,
    wnd: HWND,
    s: ui::GpuSurface,
    vidro: bool,
}
static B: Global<[Option<Bolha>; 2]> = Global::new([None, None]);
const DICA: usize = 0;
const TOAST: usize = 1;

/// a bolha de vidro está disponível: "Animações líquidas" com o vidro real do Tahoe/Golden Gate
pub fn ligada() -> bool {
    liquido::ligado() && liquid::on() && !liquid::leopard() && !liquid::system1() && backdrop::real() && !comum::liquido_gpu::falhou()
}
unsafe extern "system" fn proc_(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    match m {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            BeginPaint(h, &mut ps);
            let _ = EndPaint(h, &ps);
            LRESULT(0)
        }
        _ => DefWindowProcW(h, m, w_, l),
    }
}
fn bolha(i: usize) -> Option<&'static mut Bolha> {
    let b = &mut B.get()[i];
    if b.is_none() {
        unsafe {
            let hi = GetModuleHandleW(None).ok()?;
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc_), hInstance: hi.into(), lpszClassName: w!("WacOSBolha"), ..Default::default() });
            let ex = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_NOREDIRECTIONBITMAP;
            let back = CreateWindowExW(ex, w!("WacOSBolha"), w!(""), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).ok()?;
            let wnd = CreateWindowExW(ex, w!("WacOSBolha"), w!(""), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).ok()?;
            let vidro = backdrop::attach(back);
            let mut s = ui::GpuSurface::default();
            s.hwnd = wnd;
            *b = Some(Bolha { back, wnd, s, vidro });
        }
    }
    b.as_mut()
}
/// desenha a bolha `i` em (x, y) px da tela, `w` x `h` DIPs: o vidro `v` e o texto (DIPs da janela)
unsafe fn desenhar(i: usize, x: i32, y: i32, w: f32, h: f32, k: f32, v: &Vidro, texto: &str, tf: &IDWriteTextFormat, area: RectF, cor: liquido::Cor4) {
    let Some(b) = bolha(i) else { return };
    let (wpx, hpx) = ((w * k).ceil() as i32, (h * k).ceil() as i32);
    let fl = SWP_NOACTIVATE | SWP_SHOWWINDOW;
    let _ = SetWindowPos(b.back, HWND_TOPMOST, x, y, wpx, hpx, fl);
    let _ = SetWindowPos(b.wnd, HWND_TOPMOST, x, y, wpx, hpx, fl);
    if b.vidro {
        let pcs = [backdrop::Piece { r: rf(0.0, 0.0, wpx as f32, hpx as f32), radius: 0.0, camadas: vec![backdrop::Camada::Vidro(*v, 0)], ..Default::default() }];
        backdrop::set_pieces(b.back, wpx as f32, hpx as f32, &pcs, col(0.0, 0.0, 0.0, 0.0), 0.0);
    }
    if let Some(dc) = ui::gpu_begin(&mut b.s, wpx, hpx, k) {
        dc.Clear(Some(&col(0.0, 0.0, 0.0, 0.0)));
        if cor.a > 0.003 {
            if let Ok(br) = dc.CreateSolidColorBrush(&cor.d2d(), None) {
                dc.DrawText(&util::w(texto), tf, &area, &br, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
            }
        }
        ui::gpu_end(&mut b.s);
    }
}
fn esconder(i: usize) {
    if let Some(b) = B.get()[i].as_ref() {
        unsafe {
            let _ = ShowWindow(b.wnd, SW_HIDE);
            let _ = ShowWindow(b.back, SW_HIDE);
        }
    }
}
fn formato(tam: f32, peso: DWRITE_FONT_WEIGHT) -> IDWriteTextFormat {
    let f = ui::fmt(tam, peso);
    unsafe {
        let _ = f.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
        let _ = f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        let _ = f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
    }
    f
}
fn largura(t: &str, f: &IDWriteTextFormat) -> f32 {
    unsafe {
        ui::dw().CreateTextLayout(&util::w(t), f, 4000.0, 60.0).ok().map(|l| {
            let mut m = DWRITE_TEXT_METRICS::default();
            let _ = l.GetMetrics(&mut m);
            m.widthIncludingTrailingWhitespace
        })
    }
    .unwrap_or(60.0)
}
fn escala(p: POINT) -> (f32, MONITORINFO) {
    unsafe {
        let mon = MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST);
        let (mut dx, mut dy) = (96u32, 96u32);
        let _ = GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(mon, &mut mi);
        (dx as f32 / 96.0, mi)
    }
}

// ---- a dica
#[derive(Default)]
struct Dica {
    texto: String,
    em: POINT,
    t0: Option<std::time::Instant>,
    escuro: bool,
}
static D: Global<Option<Dica>> = Global::new(None);
const T_DICA: usize = 0x51D2;
/// a dica do rust-glass no ponteiro: `texto` (vazio = esconde). Devolve o atraso que quem chama espera antes (0,45 s)
pub const ATRASO_DICA_MS: u32 = 450;
pub fn dica(dono: HWND, texto: &str, escuro: bool) {
    let d = D.get().get_or_insert_with(Dica::default);
    if texto.is_empty() {
        d.texto.clear();
        d.t0 = None;
        esconder(DICA);
        return;
    }
    let mut c = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut c);
    }
    *d = Dica { texto: texto.to_string(), em: c, t0: Some(std::time::Instant::now()), escuro };
    quadro_dica();
    unsafe {
        SetTimer(dono, T_DICA, liquido::QUADRO_MS, Some(tique_dica)); // QUADRO_MS: 16 ms batia com a tela
    }
}
unsafe extern "system" fn tique_dica(h: HWND, _: u32, id: usize, _: u32) {
    if !quadro_dica() {
        let _ = KillTimer(h, id);
    }
}
/// um quadro da dica; false = parou de mexer
fn quadro_dica() -> bool {
    let Some(d) = D.get().as_ref() else { return false };
    let Some(t0) = d.t0 else { return false };
    if d.texto.is_empty() {
        return false;
    }
    let dur = if liquido::reduzir_movimento() { 0.08 } else { 0.16 };
    let t = (t0.elapsed().as_secs_f32() / dur).clamp(0.0, 1.0);
    let e = liquido::smoothstep(0.0, 1.0, t);
    let tf = formato(12.0, DWRITE_FONT_WEIGHT_MEDIUM);
    let tw = largura(&d.texto, &tf);
    let (k, mi) = escala(d.em);
    let size = (tw + 22.0, 17.0 + 13.0);
    // margem da sombra do vidro (shadow_radius 14, shadow_y 5: 2 × 14 + 5 + 3)
    let m = 36.0;
    let (ww, hh) = (size.0 + 2.0 * m, size.1 + 2.0 * m);
    // em cima do ponteiro, 8 pt acima (sem lugar: embaixo), dentro da tela
    let (cx, mut cy) = (d.em.x as f32 / k, d.em.y as f32 / k - 8.0 - size.1 * 0.5);
    if (cy - size.1 * 0.5) * k < mi.rcWork.top as f32 + 6.0 * k {
        cy = d.em.y as f32 / k + 22.0 + size.1 * 0.5;
    }
    let x = (((cx - ww / 2.0) * k).round() as i32).clamp(mi.rcWork.left, (mi.rcWork.right - (ww * k) as i32).max(mi.rcWork.left));
    let y = ((cy - hh / 2.0) * k).round() as i32;
    let sc = 0.9 + 0.1 * e;
    let (bw, bh) = (size.0 * sc, size.1 * sc);
    let r = rf(ww / 2.0 - bw / 2.0, hh / 2.0 - bh / 2.0, ww / 2.0 + bw / 2.0, hh / 2.0 + bh / 2.0);
    let mut mat = Material::THICK;
    mat.shadow_radius = 14.0;
    mat.shadow_y = 5.0;
    let v = Vidro::new(r, Corner::Capsule, mat).presence(e).darkness(d.escuro as u32 as f32);
    let cor = if d.escuro { liquido::Cor4::gray(0.97) } else { liquido::Cor4::gray(0.04) };
    unsafe { desenhar(DICA, x, y, ww, hh, k, &v, &d.texto, &tf, rf(m, m, m + size.0, m + size.1), cor.fade(e)) };
    t < 1.0
}

// ---- o aviso rápido
#[derive(Default)]
struct Toast {
    texto: String,
    nasceu: Option<std::time::Instant>,
    t: Spring,
    rel: liquido::Relogio,
    host: HWND,
}
static T: Global<Option<Toast>> = Global::new(None);
const T_TOAST: usize = 0x51D3;
/// mostra o aviso rápido do rust-glass no alto da tela do ponteiro (some sozinho em 2,6 s)
pub fn toast(texto: &str) {
    if !ligada() {
        return;
    }
    let Some(b) = bolha(TOAST) else { return };
    let host = b.wnd;
    let t = T.get().get_or_insert_with(Toast::default);
    t.texto = texto.to_string();
    t.nasceu = Some(std::time::Instant::now());
    if !t.t.velocity.is_finite() {
        t.t = Spring::new(0.0);
    }
    t.host = host;
    unsafe {
        SetTimer(host, T_TOAST, liquido::QUADRO_MS, Some(tique_toast));
    }
}
unsafe extern "system" fn tique_toast(h: HWND, _: u32, id: usize, _: u32) {
    if !quadro_toast() {
        let _ = KillTimer(h, id);
        esconder(TOAST);
    }
}
fn quadro_toast() -> bool {
    let Some(st) = T.get().as_mut() else { return false };
    let Some(n) = st.nasceu else { return false };
    let dt = st.rel.dt();
    let show = n.elapsed().as_secs_f32() < 2.6;
    let tune = liquido::tuning(if show { Tuning::new(0.46, 0.70) } else { Tuning::new(0.30, 1.0) });
    let moving = st.t.step(show as u32 as f32, tune, dt);
    if !show && (st.t.value < 0.01 || !moving) {
        st.nasceu = None;
        st.rel.parar();
        return false;
    }
    let tv = st.t.value;
    let tf = formato(14.0, DWRITE_FONT_WEIGHT_SEMI_BOLD);
    let tw = largura(&st.texto, &tf);
    let mut c = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut c);
    }
    let (k, mi) = escala(c);
    let full = (tw + 40.0, 46.0);
    let size = (liquido::lerp(46.0, full.0, tv), liquido::lerp(34.0, full.1, tv.min(1.1)));
    let m = 22.0 * 2.0 + 14.0 + 3.0; // a sombra do material (shadow_radius 22, shadow_y 14)
    let (ww, hh) = (full.0.max(size.0) + 2.0 * m, 24.0 + 46.0 + 2.0 * m);
    let cy = liquido::lerp(-30.0, 24.0 + 23.0, tv);
    let x = mi.rcWork.left + (((mi.rcWork.right - mi.rcWork.left) as f32 - ww * k) / 2.0).round() as i32;
    let y = mi.rcWork.top;
    let r = rf(ww / 2.0 - size.0 / 2.0, cy - size.1 / 2.0, ww / 2.0 + size.0 / 2.0, cy + size.1 / 2.0);
    let mut mat = Material::THICK;
    mat.shadow_radius = 22.0;
    mat.blur = 6.0;
    let escuro = ui::dark();
    let v = Vidro::new(r, Corner::Capsule, mat).fuse(5.0).darkness(escuro as u32 as f32);
    let cor = if escuro { liquido::Cor4::gray(0.97) } else { liquido::Cor4::gray(0.04) };
    let kk = liquido::smoothstep(0.45, 0.95, tv);
    unsafe { desenhar(TOAST, x, y, ww, hh, k, &v, &st.texto, &tf, r, cor.fade(kk)) };
    true
}
