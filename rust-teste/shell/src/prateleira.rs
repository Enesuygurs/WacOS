//! Estante na borda (opcional, `estante_borda=1`): uma aba fina na borda direita da tela principal. Soltar arquivos nela
//! guarda na Estante (a mesma lista da Ilha, %APPDATA%\Shell\estante.txt); clicar abre um painel de vidro com os itens:
//! Ctrl+V cola arquivos copiados, Enter abre, Del tira, as setas escolhem, Esc fecha; arrastar um item o leva para fora.
//! O painel também abre pelo atalho "estante" (Ajustes > Teclado) e pelo Canto Ativo "Estante", com a aba desligada.
#![allow(dead_code)]

use std::collections::HashMap;

use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Direct2D::*;
use comum::windows::Win32::Graphics::DirectWrite::*;
use comum::windows::Win32::Graphics::Dwm::*;
use comum::windows::Win32::Graphics::Gdi::{ClientToScreen, GetMonitorInfoW, MonitorFromPoint, HMONITOR, MONITORINFO, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTOPRIMARY};
use comum::windows::Win32::System::Com::*;
use comum::windows::Win32::System::DataExchange::*;
use comum::windows::Win32::System::Ole::*;
use comum::windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use comum::windows::Win32::UI::Controls::WM_MOUSELEAVE;
use comum::windows::Win32::UI::Input::KeyboardAndMouse::*;
use comum::windows::Win32::UI::Shell::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

use crate::{apps, backdrop, ilha, jogo, log, mesa, shell, ui};

/// a aba (pt): a janela inteira; a pílula desenhada é mais fina
const TAB_W: f32 = 10.0;
const TAB_H: f32 = 84.0;
/// o painel (pt)
const PW: f32 = 320.0;
const HEAD: f32 = 44.0;
const ROW: f32 = 44.0;
const FOOT: f32 = 30.0;
const VAZIO: f32 = 104.0;
const VIS: usize = 8;
const RAIO: f32 = 16.0;
const T_VIGIA: usize = 1;

struct S {
    tab: HWND,
    ts: ui::GpuSurface,
    tab_on: bool,
    tab_k: f32,
    tab_rect: RECT,
    hover: bool,
    drag: bool,
    back: HWND,
    wnd: HWND,
    ps: ui::GpuSurface,
    glass: bool,
    aberto: bool,
    k: f32,
    caixa: RECT,
    itens: Vec<String>,
    sel: usize,
    topo: usize,
    icones: HashMap<String, Option<ID2D1Bitmap>>,
    sobre: bool,
    arrastando: bool,
}
static SS: Global<Option<S>> = Global::new(None);
fn s() -> &'static mut S {
    SS.get().get_or_insert_with(|| S {
        tab: HWND::default(),
        ts: ui::GpuSurface::default(),
        tab_on: false,
        tab_k: 1.0,
        tab_rect: RECT::default(),
        hover: false,
        drag: false,
        back: HWND::default(),
        wnd: HWND::default(),
        ps: ui::GpuSurface::default(),
        glass: false,
        aberto: false,
        k: 1.0,
        caixa: RECT::default(),
        itens: Vec::new(),
        sel: 0,
        topo: 0,
        icones: HashMap::new(),
        sobre: false,
        arrastando: false,
    })
}
fn ligado() -> bool {
    shell::setting("estante_borda", "0") == "1" && !shell::foto()
}
fn principal() -> (MONITORINFO, HMONITOR) {
    unsafe {
        let hm = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(hm, &mut mi);
        (mi, hm)
    }
}
fn tela_cheia_na_frente(m: &RECT) -> bool {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.0.is_null() || mesa::is_desk_class(&shell::class_name(fg)) || apps::is_shell_window(fg) {
            return false;
        }
        let mut r = RECT::default();
        let _ = GetWindowRect(fg, &mut r);
        r.left <= m.left && r.top <= m.top && r.right >= m.right && r.bottom >= m.bottom && GetWindowLongW(fg, GWL_STYLE) as u32 & WS_CAPTION.0 == 0
    }
}

// ================= a aba
fn desenha_aba() {
    let st = s();
    let k = st.tab_k;
    let (wpx, hpx) = (st.tab_rect.right - st.tab_rect.left, st.tab_rect.bottom - st.tab_rect.top);
    let Some(dc) = ui::gpu_begin(&mut st.ts, wpx, hpx, k) else { return };
    unsafe {
        if let Ok(br) = dc.CreateSolidColorBrush(&col(0.0, 0.0, 0.0, 1.0), None) {
            let dark = ui::dark();
            let forte = st.hover || st.drag;
            let pw = if forte { 6.0 } else { 4.0 };
            let ph = if forte { TAB_H - 8.0 } else { TAB_H - 28.0 };
            let x1 = TAB_W - 2.0;
            let r = rf(x1 - pw, (TAB_H - ph) / 2.0, x1, (TAB_H + ph) / 2.0);
            // um fio de contraste em volta: a pílula aparece em fundo claro e escuro
            br.SetColor(&if dark { col(0.0, 0.0, 0.0, 0.45) } else { col(1.0, 1.0, 1.0, 0.70) });
            dc.FillRoundedRectangle(&comum::rr(rf(r.left - 1.0, r.top - 1.0, r.right + 1.0, r.bottom + 1.0), pw / 2.0 + 1.0, pw / 2.0 + 1.0), &br);
            br.SetColor(&if st.drag {
                ui::accent()
            } else if dark {
                col(1.0, 1.0, 1.0, if forte { 0.85 } else { 0.55 })
            } else {
                col(0.0, 0.0, 0.0, if forte { 0.60 } else { 0.38 })
            });
            dc.FillRoundedRectangle(&comum::rr(r, pw / 2.0, pw / 2.0), &br);
        }
    }
    ui::gpu_end(&mut st.ts);
}
fn esconde_aba() {
    let st = s();
    if st.tab_on {
        st.tab_on = false;
        unsafe {
            let _ = ShowWindow(st.tab, SW_HIDE);
        }
    }
}
/// liga, desliga ou reposiciona a aba (a cada 1 s e quando os ajustes mudam)
pub fn sync() {
    let st = s();
    if st.tab.0.is_null() {
        return;
    }
    let (mi, hm) = principal();
    if !ligado() || jogo::ativo() || tela_cheia_na_frente(&mi.rcMonitor) {
        esconde_aba();
        return;
    }
    let k = ui::scale_mon(hm);
    let (w, h) = ((TAB_W * k).round() as i32, (TAB_H * k).round() as i32);
    let cy = (mi.rcWork.top + mi.rcWork.bottom) / 2;
    let r = RECT { left: mi.rcMonitor.right - w, top: cy - h / 2, right: mi.rcMonitor.right, bottom: cy - h / 2 + h };
    unsafe {
        if r != st.tab_rect || k != st.tab_k || !st.tab_on {
            st.tab_rect = r;
            st.tab_k = k;
            let _ = SetWindowPos(st.tab, HWND_TOPMOST, r.left, r.top, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
            if !st.tab_on {
                log!("estante na borda: aba ligada");
            }
            st.tab_on = true;
            desenha_aba();
        } else {
            let _ = SetWindowPos(st.tab, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
    }
}
unsafe extern "system" fn aba_proc(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    let st = s();
    match m {
        WM_TIMER if w_.0 == T_VIGIA => {
            // o Windows pode recusar o foco ao abrir: sem foco não chega WA_INACTIVE, então o painel fecha aqui
            if st.aberto && !st.arrastando && GetForegroundWindow() != st.wnd {
                fecha();
            }
            sync();
            LRESULT(0)
        }
        WM_NCHITTEST => LRESULT(HTCLIENT as isize),
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_SETCURSOR => {
            SetCursor(LoadCursorW(None, IDC_HAND).unwrap_or_default());
            LRESULT(1)
        }
        WM_MOUSEMOVE => {
            if !st.hover {
                st.hover = true;
                let mut tme = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
                let _ = TrackMouseEvent(&mut tme);
                desenha_aba();
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            st.hover = false;
            desenha_aba();
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            alterna();
            LRESULT(0)
        }
        WM_DISPLAYCHANGE | WM_DPICHANGED => {
            st.tab_rect = RECT::default();
            sync();
            LRESULT(0)
        }
        _ => DefWindowProcW(h, m, w_, l),
    }
}

// ================= o painel
fn altura() -> f32 {
    let n = s().itens.len();
    HEAD + if n == 0 { VAZIO } else { ROW * n.min(VIS) as f32 + 8.0 } + FOOT
}
fn recarrega() {
    let st = s();
    // os mais novos em cima
    st.itens = ilha::estante().into_iter().rev().filter(|p| std::path::Path::new(p).exists()).collect();
    st.sel = st.sel.min(st.itens.len().saturating_sub(1));
    st.topo = st.topo.min(st.itens.len().saturating_sub(VIS));
}
/// o painel ao lado da aba (ou na borda direita da tela do ponteiro, com a aba desligada)
fn posiciona() {
    let st = s();
    unsafe {
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let hm = if st.tab_on {
            principal().1
        } else {
            let mut p = POINT::default();
            let _ = GetCursorPos(&mut p);
            MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST)
        };
        let _ = GetMonitorInfoW(hm, &mut mi);
        st.k = ui::scale_mon(hm);
        let k = st.k;
        let (w, h) = ((PW * k).round() as i32, (altura() * k).round() as i32);
        let a = mi.rcWork;
        let x = mi.rcMonitor.right.min(a.right) - w - ((TAB_W + 10.0) * k).round() as i32;
        let cy = if st.tab_on { (st.tab_rect.top + st.tab_rect.bottom) / 2 } else { (a.top + a.bottom) / 2 };
        let y = (cy - h / 2).clamp(a.top + 8, (a.bottom - 8 - h).max(a.top + 8));
        st.caixa = RECT { left: x, top: y, right: x + w, bottom: y + h };
        let _ = SetWindowPos(st.back, HWND_TOPMOST, x, y, w, h, SWP_NOACTIVATE);
        let _ = SetWindowPos(st.wnd, HWND_TOPMOST, x, y, w, h, SWP_NOACTIVATE);
    }
}
fn tint(dark: bool) -> Cor {
    if dark {
        col(0.15, 0.15, 0.16, 0.55)
    } else {
        col(0.96, 0.96, 0.95, 0.40)
    }
}
fn icone(dc: &ID2D1DeviceContext, p: &str) -> Option<ID2D1Bitmap> {
    let st = s();
    if let Some(b) = st.icones.get(p) {
        return b.clone();
    }
    let b = ui::file_image(p, 64).and_then(|i| ui::bitmap(dc, i.w, i.h, &i.px));
    st.icones.insert(p.into(), b.clone());
    b
}
fn pinta() {
    let st = s();
    if !st.aberto {
        return;
    }
    let k = st.k;
    let (pw, ph) = (PW, altura());
    let (wpx, hpx) = (st.caixa.right - st.caixa.left, st.caixa.bottom - st.caixa.top);
    let Some(dc) = ui::gpu_begin(&mut st.ps, wpx, hpx, k) else { return };
    let dark = ui::dark();
    let t = tint(dark);
    unsafe {
        let Ok(br) = dc.CreateSolidColorBrush(&col(0.0, 0.0, 0.0, 1.0), None) else {
            ui::gpu_end(&mut st.ps);
            return;
        };
        if !st.glass {
            br.SetColor(&if dark { col(0.17, 0.17, 0.18, 0.96) } else { col(0.93, 0.93, 0.93, 0.96) });
            dc.FillRoundedRectangle(&comum::rr(rf(0.0, 0.0, pw, ph), RAIO, RAIO), &br);
        }
        br.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.14) } else { col(1.0, 1.0, 1.0, 0.45) });
        dc.DrawRoundedRectangle(&comum::rr(rf(0.5, 0.5, pw - 0.5, ph - 0.5), RAIO - 0.5, RAIO - 0.5), &br, 1.0, None);
        let (fg, cinza) = if dark { (col(1.0, 1.0, 1.0, 0.92), col(1.0, 1.0, 1.0, 0.55)) } else { (col(0.0, 0.0, 0.0, 0.85), col(0.0, 0.0, 0.0, 0.50)) };
        // cabeçalho
        let titulo = ui::fmt(14.0, DWRITE_FONT_WEIGHT_SEMI_BOLD);
        let normal = ui::fmt(13.0, DWRITE_FONT_WEIGHT_NORMAL);
        let pequeno = ui::fmt(11.0, DWRITE_FONT_WEIGHT_NORMAL);
        let centro = ui::format(11.0, DWRITE_FONT_WEIGHT_NORMAL, false, DWRITE_TEXT_ALIGNMENT_CENTER);
        br.SetColor(&fg);
        ui::text(&dc, &tr_pick("Estante", "Shelf"), &titulo, rf(16.0, 0.0, pw - 80.0, HEAD), &br);
        let n = st.itens.len();
        if n > 0 {
            let direita = ui::format(11.0, DWRITE_FONT_WEIGHT_NORMAL, false, DWRITE_TEXT_ALIGNMENT_TRAILING);
            br.SetColor(&cinza);
            let c = if n == 1 { tr_pick("1 item", "1 item") } else { format!("{n} {}", tr_pick("itens", "items")) };
            ui::text(&dc, &c, &direita, rf(pw - 120.0, 0.0, pw - 16.0, HEAD), &br);
        }
        br.SetColor(&col(cinza.r, cinza.g, cinza.b, 0.25));
        dc.FillRectangle(&rf(12.0, HEAD - 0.5, pw - 12.0, HEAD + 0.5), &br);
        let y0 = HEAD;
        if n == 0 {
            let bx = rf(12.0, y0 + 10.0, pw - 12.0, y0 + VAZIO - 10.0);
            br.SetColor(&if st.sobre { ui::accent() } else { col(cinza.r, cinza.g, cinza.b, 0.45) });
            dc.DrawRoundedRectangle(&comum::rr(bx, 12.0, 12.0), &br, 1.5, None);
            br.SetColor(&cinza);
            ui::text(&dc, &tr_pick("Arraste arquivos para cá ou cole com Ctrl+V", "Drop files here or paste with Ctrl+V"), &centro, bx, &br);
        } else {
            for i in st.topo..(st.topo + VIS).min(n) {
                let y = y0 + 4.0 + (i - st.topo) as f32 * ROW;
                let row = rf(8.0, y, pw - 8.0, y + ROW);
                let escolhido = i == st.sel;
                if escolhido {
                    br.SetColor(&ui::accent());
                    dc.FillRoundedRectangle(&comum::rr(row, 8.0, 8.0), &br);
                }
                let p = st.itens[i].clone();
                let ic = rf(16.0, y + 8.0, 44.0, y + 36.0);
                if let Some(b) = icone(&dc, &p) {
                    let sz = b.GetSize();
                    let kk = (28.0 / sz.width).min(28.0 / sz.height);
                    let (iw, ih) = (sz.width * kk, sz.height * kk);
                    let (cx, cy) = ((ic.left + ic.right) / 2.0, (ic.top + ic.bottom) / 2.0);
                    dc.DrawBitmap(&b, Some(&rf(cx - iw / 2.0, cy - ih / 2.0, cx + iw / 2.0, cy + ih / 2.0)), 1.0, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None);
                }
                let (nome, pasta) = match p.rfind('\\') {
                    Some(j) => (&p[j + 1..], &p[..j]),
                    None => (p.as_str(), ""),
                };
                br.SetColor(&if escolhido { col(1.0, 1.0, 1.0, 1.0) } else { fg });
                ui::text(&dc, nome, &normal, rf(54.0, y + 4.0, pw - 16.0, y + 24.0), &br);
                br.SetColor(&if escolhido { col(1.0, 1.0, 1.0, 0.75) } else { cinza });
                ui::text(&dc, pasta, &pequeno, rf(54.0, y + 23.0, pw - 16.0, y + 39.0), &br);
            }
            if st.sobre {
                br.SetColor(&ui::accent());
                dc.DrawRoundedRectangle(&comum::rr(rf(4.0, y0 + 2.0, pw - 4.0, ph - FOOT - 2.0), 10.0, 10.0), &br, 2.0, None);
            }
        }
        br.SetColor(&cinza);
        let dica = tr_pick("Ctrl+V cola \u{00B7} Enter abre \u{00B7} Del tira \u{00B7} arraste para fora", "Ctrl+V pastes \u{00B7} Enter opens \u{00B7} Del removes \u{00B7} drag out");
        ui::text(&dc, &dica, &centro, rf(8.0, ph - FOOT, pw - 8.0, ph - 6.0), &br);
    }
    ui::gpu_end(&mut st.ps);
    if st.glass {
        backdrop::set(st.back, wpx as f32, hpx as f32, RAIO * k, t);
    }
}
/// a lista mudou: tamanho, posição e desenho de novo
fn refaz() {
    if !s().aberto {
        return;
    }
    recarrega();
    posiciona();
    pinta();
}
pub fn abre() {
    let st = s();
    if st.wnd.0.is_null() || shell::foto() {
        return;
    }
    st.sel = 0;
    st.topo = 0;
    st.aberto = true;
    recarrega();
    posiciona();
    unsafe {
        let _ = ShowWindow(st.back, SW_SHOWNOACTIVATE);
        let _ = ShowWindow(st.wnd, SW_SHOW);
        shell::traz_pra_frente(st.wnd);
        let _ = SetFocus(st.wnd);
    }
    pinta();
}
pub fn fecha() {
    let st = s();
    if !st.aberto {
        return;
    }
    st.aberto = false;
    st.sobre = false;
    st.icones.clear();
    unsafe {
        let _ = ShowWindow(st.wnd, SW_HIDE);
        let _ = ShowWindow(st.back, SW_HIDE);
    }
}
/// o atalho, o Canto Ativo e o clique na aba
pub fn alterna() {
    if s().aberto {
        fecha();
    } else {
        abre();
    }
}
fn linha_em(y_px: i32) -> Option<usize> {
    let st = s();
    let y = y_px as f32 / st.k - HEAD - 4.0;
    if y < 0.0 {
        return None;
    }
    let i = st.topo + (y / ROW) as usize;
    (i < st.itens.len() && i < st.topo + VIS).then_some(i)
}
fn ve_escolhido() {
    let st = s();
    if st.sel < st.topo {
        st.topo = st.sel;
    } else if st.sel >= st.topo + VIS {
        st.topo = st.sel + 1 - VIS;
    }
}
fn abre_item(i: usize) {
    let Some(p) = s().itens.get(i).cloned() else { return };
    log!("estante na borda: abre {p}");
    fecha();
    shell::abrir(None, &p, "", "", SW_SHOWNORMAL);
}
fn tira_item(i: usize) {
    let Some(p) = s().itens.get(i).cloned() else { return };
    ilha::estante_tira(&p);
    refaz();
}
/// Ctrl+V: os arquivos copiados (CF_HDROP) entram na Estante
fn cola() {
    let st = s();
    let mut n = 0;
    unsafe {
        if IsClipboardFormatAvailable(CF_HDROP.0 as u32).is_err() || OpenClipboard(st.wnd).is_err() {
            return;
        }
        if let Ok(hd) = GetClipboardData(CF_HDROP.0 as u32) {
            let hd = HDROP(hd.0);
            let total = DragQueryFileW(hd, 0xFFFF_FFFF, None).min(200);
            for k in 0..total {
                let mut f = vec![0u16; DragQueryFileW(hd, k, None) as usize + 1];
                DragQueryFileW(hd, k, Some(&mut f));
                let p = from_w(&f);
                if !p.is_empty() {
                    ilha::estante_adiciona(&p);
                    n += 1;
                }
            }
        }
        let _ = CloseClipboard();
    }
    if n > 0 {
        log!("estante na borda: {n} arquivo(s) colados");
        st.sel = 0;
        st.topo = 0;
        refaz();
    }
}
unsafe extern "system" fn painel_proc(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    let st = s();
    match m {
        WM_ACTIVATE => {
            if (w_.0 & 0xFFFF) as u32 == WA_INACTIVE && !st.arrastando {
                fecha();
            }
            LRESULT(0)
        }
        WM_MOUSEACTIVATE => LRESULT(MA_ACTIVATE as isize),
        WM_SETCURSOR => {
            SetCursor(LoadCursorW(None, IDC_ARROW).unwrap_or_default());
            LRESULT(1)
        }
        WM_KEYDOWN => {
            let ctrl = GetKeyState(VK_CONTROL.0 as i32) < 0;
            let n = st.itens.len();
            match VIRTUAL_KEY(w_.0 as u16) {
                VK_ESCAPE => fecha(),
                VK_UP if n > 0 => {
                    st.sel = st.sel.saturating_sub(1);
                    ve_escolhido();
                    pinta();
                }
                VK_DOWN if n > 0 => {
                    st.sel = (st.sel + 1).min(n - 1);
                    ve_escolhido();
                    pinta();
                }
                VK_RETURN if n > 0 => abre_item(st.sel),
                VK_DELETE | VK_BACK if n > 0 => tira_item(st.sel),
                k if ctrl && k.0 == 'V' as u16 => cola(),
                _ => {}
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let (x, y) = (get_x_lparam(l), get_y_lparam(l));
            if let Some(i) = linha_em(y) {
                st.sel = i;
                pinta();
                // arrastou: o item vai para fora (Finder, mesa, um app); só clicou: fica escolhido
                let mut pt = POINT { x, y };
                let _ = ClientToScreen(h, &mut pt);
                if DragDetect(h, pt).as_bool() {
                    if let Some(p) = st.itens.get(i).cloned() {
                        st.arrastando = true;
                        ilha::estante_arrasta(&p);
                        st.arrastando = false;
                        refaz();
                    }
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONDBLCLK => {
            if let Some(i) = linha_em(get_y_lparam(l)) {
                abre_item(i);
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let d = ((w_.0 >> 16) & 0xFFFF) as u16 as i16;
            let n = st.itens.len();
            if n > VIS {
                st.topo = if d > 0 { st.topo.saturating_sub(1) } else { (st.topo + 1).min(n - VIS) };
                pinta();
            }
            LRESULT(0)
        }
        WM_DPICHANGED => {
            refaz();
            LRESULT(0)
        }
        _ => DefWindowProcW(h, m, w_, l),
    }
}

// ================= soltar arquivos (na aba e no painel)
#[implement(IDropTarget)]
struct Alvo {
    painel: bool,
    ok: std::cell::Cell<bool>,
}
fn tem_arquivos(d: Option<&IDataObject>) -> bool {
    let fe = FORMATETC { cfFormat: CF_HDROP.0, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 };
    d.is_some_and(|d| unsafe { d.QueryGetData(&fe) } == S_OK)
}
fn marca(painel: bool, on: bool) {
    let st = s();
    if painel {
        st.sobre = on;
        pinta();
    } else {
        st.drag = on;
        desenha_aba();
    }
}
impl IDropTarget_Impl for Alvo_Impl {
    fn DragEnter(&self, d: Option<&IDataObject>, _: MODIFIERKEYS_FLAGS, _: &POINTL, e: *mut DROPEFFECT) -> Result<()> {
        let ok = tem_arquivos(d);
        self.ok.set(ok);
        unsafe { *e = if ok { DROPEFFECT_COPY } else { DROPEFFECT_NONE } };
        if ok {
            marca(self.painel, true);
        }
        Ok(())
    }
    fn DragOver(&self, _: MODIFIERKEYS_FLAGS, _: &POINTL, e: *mut DROPEFFECT) -> Result<()> {
        unsafe { *e = if self.ok.get() { DROPEFFECT_COPY } else { DROPEFFECT_NONE } };
        Ok(())
    }
    fn DragLeave(&self) -> Result<()> {
        marca(self.painel, false);
        Ok(())
    }
    fn Drop(&self, d: Option<&IDataObject>, _: MODIFIERKEYS_FLAGS, _: &POINTL, e: *mut DROPEFFECT) -> Result<()> {
        let files = crate::dock::files_of(d);
        for f in &files {
            ilha::estante_adiciona(f);
        }
        unsafe { *e = if files.is_empty() { DROPEFFECT_NONE } else { DROPEFFECT_COPY } };
        if !files.is_empty() {
            log!("estante na borda: {} arquivo(s) guardados", files.len());
        }
        marca(self.painel, false);
        let st = s();
        st.sel = 0;
        st.topo = 0;
        refaz();
        Ok(())
    }
}

pub fn create(hi: HINSTANCE) -> bool {
    if shell::foto() {
        return true;
    }
    let st = s();
    unsafe {
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(aba_proc), hInstance: hi, lpszClassName: w!("ShellEstanteAba"), ..Default::default() });
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(def_proc), hInstance: hi, lpszClassName: w!("ShellEstanteFundo"), ..Default::default() });
        RegisterClassW(&WNDCLASSW { style: CS_DBLCLKS, lpfnWndProc: Some(painel_proc), hInstance: hi, lpszClassName: w!("ShellEstante"), ..Default::default() });
        let ex = WS_EX_TOPMOST | WS_EX_TOOLWINDOW;
        st.tab = CreateWindowExW(ex | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP, w!("ShellEstanteAba"), w!(""), WS_POPUP, 0, 0, 1, 1, None, None, hi, None).unwrap_or_default();
        st.back = CreateWindowExW(ex | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP, w!("ShellEstanteFundo"), w!(""), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).unwrap_or_default();
        st.wnd = CreateWindowExW(ex | WS_EX_NOREDIRECTIONBITMAP, w!("ShellEstante"), w!("Estante"), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).unwrap_or_default();
        if st.tab.0.is_null() || st.back.0.is_null() || st.wnd.0.is_null() {
            log!("estante na borda: sem janelas");
            return true;
        }
        st.glass = backdrop::attach(st.back);
        if !st.glass {
            let _ = DestroyWindow(st.back);
            st.back = CreateWindowExW(ex | WS_EX_NOACTIVATE, w!("ShellEstanteFundo"), w!(""), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).unwrap_or_default();
            ui::acrylic(st.back, if ui::dark() { 0xC020_1E1E } else { 0xC0F6_F6F6 });
        }
        let corner: u32 = if st.glass { 1 } else { 2 };
        let _ = DwmSetWindowAttribute(st.back, DWMWINDOWATTRIBUTE(33), &corner as *const _ as *const _, 4);
        let none: u32 = 0xFFFF_FFFE;
        let _ = DwmSetWindowAttribute(st.back, DWMWINDOWATTRIBUTE(34), &none as *const _ as *const _, 4);
        st.ts.hwnd = st.tab;
        st.ps.hwnd = st.wnd;
        for (h, painel) in [(st.tab, false), (st.wnd, true)] {
            let dt: IDropTarget = Alvo { painel, ok: std::cell::Cell::new(false) }.into();
            let _ = RegisterDragDrop(h, &dt);
        }
        apps::ours().push(st.tab);
        apps::ours().push(st.back);
        apps::ours().push(st.wnd);
        SetTimer(st.tab, T_VIGIA, 1000, None);
    }
    sync();
    log!("estante na borda: {}", if ligado() { "ligada" } else { "desligada" });
    true
}
unsafe extern "system" fn def_proc(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    match m {
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        _ => DefWindowProcW(h, m, w_, l),
    }
}
