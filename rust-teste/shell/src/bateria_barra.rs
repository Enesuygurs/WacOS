//! O painel da Bateria da barra de menus, como o do macOS: clicar no item da bateria abre, logo abaixo dele, um
//! painel de vidro com "Bateria" e a porcentagem, a fonte de energia e "Ajustes de Bateria…". Antes era um menu comum
//! (ctxmenu), que abria sem a animação e com outra cara que a dos painéis do Wi-Fi e do Som. O vidro, a abertura e o
//! fechamento (perde o foco, Esc, clique de novo no item) são os do painel do Tempo (clima_barra.rs).
//! Sequoia: as medidas, as linhas (o tempo até carregar e os apps que gastam muita energia) e o lugar do menu são os de
//! um print do menu da Bateria do macOS Sequoia a 2x; o fundo continua o nosso.

use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Direct2D::*;
use comum::windows::Win32::Graphics::DirectWrite::*;
use comum::windows::Win32::Graphics::Dwm::*;
use comum::windows::Win32::Devices::DeviceAndDriverInstallation::*;
use comum::windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST, PAINTSTRUCT};
use comum::windows::Win32::Storage::FileSystem::{CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING};
use comum::windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS};
use comum::windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use comum::windows::Win32::System::Threading::{GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
use comum::windows::Win32::System::IO::DeviceIoControl;
use std::collections::HashMap;
use comum::windows::Win32::System::SystemInformation::GetTickCount;
use comum::windows::Win32::UI::Controls::WM_MOUSELEAVE;
use comum::windows::Win32::UI::Input::KeyboardAndMouse::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

use crate::{anim, apps, backdrop, liquid, menubar, shell, ui};

// medidas (pt) iguais às do painel do Wi-Fi: o título a 10, o rodapé de 34 com o item de ajustes
const PAD: f32 = 14.0;
const TOPO_H: f32 = 56.0; // título + fonte de energia
const RODAPE_H: f32 = 34.0;
const WM_BAT_FRAME: u32 = WM_APP + 94;

// Sequoia: medidas (pt) do menu da Bateria num print do macOS Sequoia a 2x, a partir do canto de cima à esquerda do painel
const SEQ_W: f32 = 299.0;
const SEQ_R: f32 = 7.0; // o mesmo canto dos outros menus da barra (som::menu_r)
/// o texto e os separadores começam a 14,5 da borda (e acabam a 14,5 do outro lado)
const SEQ_X: f32 = 14.5;
/// linhas de base: "Bateria" e a porcentagem; a fonte de energia
const SEQ_BASE_TITULO: f32 = 27.0;
const SEQ_BASE_FONTE: f32 = 50.5;
/// de uma linha de 12 pt à seguinte ("36 min até carregar totalmente" logo embaixo da fonte de energia)
const SEQ_LINHA: f32 = 16.5;
/// da última linha de base ao separador; do separador à linha de base de baixo; separadores de 1 pt
const SEQ_ATE_SEP: f32 = 11.0;
const SEQ_DEPOIS_SEP: f32 = 21.5;
const SEQ_ATE_SEP2: f32 = 11.5;
const SEQ_DEPOIS_SEP2: f32 = 21.0;
/// da linha de base de "Ajustes de Bateria…" ao fim do painel
const SEQ_FUNDO: f32 = 12.5;
/// os apps que gastam muita energia: linhas de 22 como as dos menus, com o ícone de 16
const SEQ_LINHA_APP: f32 = 22.0;
/// um app gasta muita energia quando usou em média pelo menos 1/4 de um núcleo desde a amostra anterior
const ENERGIA_MIN: f64 = 0.25;
const ENERGIA_MAX_APPS: usize = 6;
/// uma amostra do processador por app a cada 2 min (o menu compara com a de antes)
const T_AMOSTRA: usize = 0xBA7;
const AMOSTRA_MS: u32 = 120_000;

#[derive(Default)]
struct S {
    wnd: HWND,
    back: HWND,
    s: ui::GpuSurface,
    glass: bool,
    open: bool,
    open_at: f64,
    closed_at: u32,
    hover: bool,
    ajustes: RectF,
    pct: i32,
    carregador: bool,
    /// carregando: minutos até a carga completa (o que a bateria informa); None: sem a linha
    minutos: Option<u32>,
    /// os apps que gastam muita energia: nome, largura e altura do ícone, ícone (BGRA pré-multiplicado)
    energia: Vec<(String, u32, u32, Vec<u8>)>,
    amostra_velha: Option<Amostra>,
    amostra_nova: Option<Amostra>,
    /// o relógio das amostras ligado: só no Sequoia, com bateria, depois de o menu abrir a primeira vez
    amostrando: bool,
}
#[derive(Default)]
struct Amostra {
    quando: u32,
    /// nome do .exe em minúsculas -> tempo de processador somado de todos os processos dele (100 ns)
    cpu: HashMap<String, u64>,
}
static SS: Global<Option<S>> = Global::new(None);
fn s() -> &'static mut S {
    SS.get().get_or_insert_with(S::default)
}

// ================= cores (as do painel do Wi-Fi, para o fundo ficar igual)
struct Pal {
    tint: Cor,
    text: Cor,
    text2: Cor,
    info: Cor,
    sep: Cor,
    hover: Cor,
}
fn colors() -> Pal {
    if ui::dark() {
        return Pal { tint: if seq() && !liquid::system1() && comum::tema::sequoia() { crate::som::tinta_sequoia(true) } else { col(0.13, 0.13, 0.14, 0.62) }, text: col(1.0, 1.0, 1.0, 0.92), text2: col(1.0, 1.0, 1.0, 0.50), info: col(1.0, 1.0, 1.0, 0.82), sep: col(1.0, 1.0, 1.0, 0.12), hover: col(1.0, 1.0, 1.0, 0.10) };
    }
    Pal {
        tint: if liquid::on() { col(1.0, 1.0, 1.0, 0.62) } else if seq() && !liquid::system1() && comum::tema::sequoia() { crate::som::tinta_sequoia(false) } else { col(0.97, 0.97, 0.98, 0.66) },
        text: col(0.0, 0.0, 0.0, 0.86),
        text2: col(0.0, 0.0, 0.0, 0.48),
        // Sequoia: as linhas de 12 pt são um pouco mais claras que o título (print do Mac: 0,77 contra 0,86 de preto)
        info: col(0.0, 0.0, 0.0, 0.77),
        sep: col(0.0, 0.0, 0.0, 0.10),
        hover: col(0.0, 0.0, 0.0, 0.07),
    }
}
/// o menu medido no Mac só no Sequoia; o Tahoe e o Leopard continuam com o painel de antes
fn seq() -> bool {
    !liquid::on() && !liquid::leopard()
}
fn raio() -> f32 {
    if liquid::on() {
        14.0
    } else if seq() {
        SEQ_R
    } else {
        12.0
    }
}
/// a largura do painel do Wi-Fi, para os dois ficarem iguais (Sequoia: a do menu da Bateria do Mac)
fn larg() -> f32 {
    if liquid::on() {
        308.0
    } else if seq() {
        SEQ_W
    } else {
        320.0
    }
}
fn altura() -> f32 {
    if seq() {
        return lay(s()).h;
    }
    TOPO_H + RODAPE_H
}
/// Sequoia: onde fica cada linha (as linhas de base, os separadores e a linha dos ajustes), conforme o que o menu mostra
struct Lay {
    tempo: Option<f32>,
    sep1: f32,
    energia: f32,
    apps: Vec<f32>,
    sep2: f32,
    ajustes: f32,
    h: f32,
}
fn lay(st: &S) -> Lay {
    let mut y = SEQ_BASE_FONTE;
    let tempo = st.minutos.map(|_| {
        y += SEQ_LINHA;
        y
    });
    let sep1 = y + SEQ_ATE_SEP;
    let energia = sep1 + SEQ_DEPOIS_SEP;
    // os apps embaixo do título da seção, em linhas de 22 com a base a 15,5 do topo (como a de um texto de 13 nos menus)
    let apps: Vec<f32> = (0..st.energia.len()).map(|i| energia + 6.0 + i as f32 * SEQ_LINHA_APP).collect();
    let ultima = apps.last().map(|t| t + 15.5).unwrap_or(energia);
    let sep2 = ultima + SEQ_ATE_SEP2;
    let ajustes = sep2 + SEQ_DEPOIS_SEP2;
    Lay { tempo, sep1, energia, apps, sep2, ajustes, h: ajustes + SEQ_FUNDO }
}
/// texto com a linha de base em `base`, entre x0 e x1 (alinhamento do formato)
unsafe fn texto_base(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, t: &str, x0: f32, x1: f32, base: f32, tf: &IDWriteTextFormat, c: Cor) {
    let Ok(l) = ui::dw().CreateTextLayout(&w(t), tf, (x1 - x0).max(1.0), 64.0) else { return };
    // o formato vem centrado na vertical: aqui a linha fica no topo, para a base cair em `base`
    let _ = l.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
    let mut lm = [DWRITE_LINE_METRICS::default(); 2];
    let mut n = 0u32;
    let _ = l.GetLineMetrics(Some(&mut lm), &mut n);
    let b = if n > 0 { lm[0].baseline } else { 0.0 };
    br.SetColor(&c);
    dc.DrawTextLayout(pt(x0, base - b), &l, br, D2D1_DRAW_TEXT_OPTIONS_CLIP);
}
/// "36 min" / "1 h 5 min", como o Mac escreve o tempo até carregar
fn tempo_texto(min: u32) -> String {
    let (h, m) = (min / 60, min % 60);
    if h == 0 {
        tr("{m} min").replace("{m}", &m.to_string())
    } else {
        tr("{h} h {m} min").replace("{h}", &h.to_string()).replace("{m}", &m.to_string())
    }
}
fn sc() -> f32 {
    ui::scale(s().wnd)
}
unsafe fn text(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, t: &str, r: RectF, tf: &IDWriteTextFormat, c: Cor) {
    br.SetColor(&c);
    dc.DrawText(&w(t), tf, &r, br, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
}
fn layer(dc: &ID2D1DeviceContext, op: f32) {
    let lp = D2D1_LAYER_PARAMETERS1 { contentBounds: rf(-1e7, -1e7, 1e7, 1e7), geometricMask: std::mem::ManuallyDrop::new(None), maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, maskTransform: mat::ident(), opacity: op, opacityBrush: std::mem::ManuallyDrop::new(None), layerOptions: D2D1_LAYER_OPTIONS1_NONE };
    unsafe { dc.PushLayer(&lp, None) };
}

unsafe fn paint_on(dc: &ID2D1DeviceContext, fade: f32) {
    let st = s();
    let (mw, h, r) = (larg(), altura(), raio());
    let p = colors();
    let dark = ui::dark();
    let Ok(br) = dc.CreateSolidColorBrush(&p.text, None) else { return };
    let rt: ID2D1RenderTarget = dc.cast().unwrap();
    let all = rf(0.0, 0.0, mw, h);
    layer(dc, fade);
    if !st.glass {
        br.SetColor(&if dark { col(0.17, 0.17, 0.18, 0.85) } else { col(0.965, 0.965, 0.965, 0.85) });
        dc.FillRoundedRectangle(&rr(all, r, r), &br);
    }
    if liquid::on() {
        liquid::rim0(&rt, all, r, dark);
    } else {
        // borda dos menus do Sequoia: escura por fora, clara por dentro
        br.SetColor(&if dark { col(0.0, 0.0, 0.0, 0.45) } else { col(0.0, 0.0, 0.0, 0.12) });
        dc.DrawRoundedRectangle(&rr(rf(0.5, 0.5, mw - 0.5, h - 0.5), r, r), &br, 1.0, None);
        br.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.14) } else { col(1.0, 1.0, 1.0, 0.5) });
        dc.DrawRoundedRectangle(&rr(rf(1.5, 1.5, mw - 1.5, h - 1.5), r - 1.0, r - 1.0), &br, 1.0, None);
    }
    if seq() {
        paint_seq(dc, &br, mw, &p);
        dc.PopLayer();
        return;
    }
    let left = DWRITE_TEXT_ALIGNMENT_LEADING;
    // 1ª linha: "Bateria" em negrito e a porcentagem à direita, em cinza (como no Mac)
    text(dc, &br, &tr("Bateria"), rf(PAD, 10.0, mw - 70.0, 32.0), &ui::format(13.5, DWRITE_FONT_WEIGHT_BOLD, false, left), p.text);
    text(dc, &br, &format!("{}%", st.pct), rf(mw - 90.0, 10.0, mw - PAD, 32.0), &ui::format(13.0, DWRITE_FONT_WEIGHT_NORMAL, false, DWRITE_TEXT_ALIGNMENT_TRAILING), p.text2);
    // 2ª linha: a fonte de energia
    let fonte = tr(if st.carregador { "Fonte de Energia: Carregador" } else { "Fonte de Energia: Bateria" });
    text(dc, &br, &fonte, rf(PAD, 32.0, mw - PAD, 50.0), &ui::format(13.0, DWRITE_FONT_WEIGHT_NORMAL, false, left), p.text2);
    // rodapé: Ajustes de Bateria…
    let y = TOPO_H;
    br.SetColor(&p.sep);
    dc.FillRectangle(&rf(10.0, y, mw - 10.0, y + 1.0 / sc()), &br);
    st.ajustes = rf(5.0, y + 4.0, mw - 5.0, h - 4.0);
    if st.hover {
        br.SetColor(&p.hover);
        dc.FillRoundedRectangle(&rr(st.ajustes, 6.0, 6.0), &br);
    }
    text(dc, &br, &tr("Ajustes de Bateria…"), rf(PAD, st.ajustes.top, mw - PAD, st.ajustes.bottom), &ui::format(13.0, DWRITE_FONT_WEIGHT_NORMAL, false, left), p.text);
    dc.PopLayer();
}
/// Sequoia: o menu da Bateria do Mac
unsafe fn paint_seq(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, mw: f32, p: &Pal) {
    let st = s();
    let l = lay(st);
    let left = DWRITE_TEXT_ALIGNMENT_LEADING;
    let (x0, x1) = (SEQ_X, mw - SEQ_X);
    let f12 = ui::format(12.0, DWRITE_FONT_WEIGHT_NORMAL, false, left);
    let f13 = ui::format(13.0, DWRITE_FONT_WEIGHT_NORMAL, false, left);
    // "Bateria" em negrito e a porcentagem à direita, as duas de 13 e na cor do texto
    texto_base(dc, br, &tr("Bateria"), x0, x1 - 60.0, SEQ_BASE_TITULO, &ui::format(13.0, DWRITE_FONT_WEIGHT_BOLD, false, left), p.text);
    texto_base(dc, br, &format!("{}%", st.pct), x1 - 80.0, x1, SEQ_BASE_TITULO, &ui::format(13.0, DWRITE_FONT_WEIGHT_NORMAL, false, DWRITE_TEXT_ALIGNMENT_TRAILING), p.text);
    let fonte = tr(if st.carregador { "Fonte de Energia: Carregador" } else { "Fonte de Energia: Bateria" });
    texto_base(dc, br, &fonte, x0, x1, SEQ_BASE_FONTE, &f12, p.info);
    if let (Some(b), Some(m)) = (l.tempo, st.minutos) {
        texto_base(dc, br, &tr("{t} até carregar totalmente").replace("{t}", &tempo_texto(m)), x0, x1, b, &f12, p.info);
    }
    br.SetColor(&p.sep);
    dc.FillRectangle(&rf(x0, l.sep1, x1, l.sep1 + 1.0), br);
    if st.energia.is_empty() {
        texto_base(dc, br, &tr("Nenhum App Usando Energia Significativa"), x0, x1, l.energia, &f12, p.info);
    } else {
        texto_base(dc, br, &tr("Usando Energia Significativa"), x0, x1, l.energia, &f12, p.info);
        let rt: ID2D1RenderTarget = dc.cast().unwrap();
        for ((nome, iw, ih, px), top) in st.energia.iter().zip(l.apps.iter()) {
            if let Some(b) = ui::bitmap(&rt, *iw, *ih, px) {
                dc.DrawBitmap(&b, Some(&rf(x0, top + 3.0, x0 + 16.0, top + 19.0)), 1.0, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None);
            }
            texto_base(dc, br, nome, x0 + 22.0, x1, top + 15.5, &f13, p.text);
        }
    }
    br.SetColor(&p.sep);
    dc.FillRectangle(&rf(x0, l.sep2, x1, l.sep2 + 1.0), br);
    // "Ajustes de Bateria…" numa linha de menu (22, a base a 15,5 do topo): passando o mouse, o destaque dos menus
    st.ajustes = rf(5.0, l.ajustes - 15.5, mw - 5.0, l.ajustes + 6.5);
    let mut c = p.text;
    if st.hover {
        br.SetColor(&ui::destaque_ou(col(0.04, 0.40, 0.95, 1.0)));
        dc.FillRoundedRectangle(&rr(st.ajustes, 4.0, 4.0), br);
        c = col(1.0, 1.0, 1.0, 1.0);
    }
    texto_base(dc, br, &tr("Ajustes de Bateria…"), x0, x1, l.ajustes, &f13, c);
}
fn paint() {
    let st = s();
    if !st.open {
        return;
    }
    let k = sc();
    let (wpx, hpx) = ((larg() * k).round() as i32, (altura() * k).round() as i32);
    let mo = anim::painel_barra(anim::now() - st.open_at);
    let Some(dc) = ui::gpu_begin(&mut st.s, wpx, hpx, k) else { return };
    unsafe { paint_on(&dc, mo.fade) };
    ui::gpu_end(&mut st.s);
    ui::gpu_scale(&st.s, mo.scale, wpx as f32 / 2.0, 0.0);
    if st.glass {
        let tint = colors().tint;
        if liquid::on() && backdrop::real() {
            backdrop::set_pieces(st.back, wpx as f32, hpx as f32, &[backdrop::Piece { r: rf(0.0, 0.0, wpx as f32, hpx as f32), radius: raio() * k, ..Default::default() }], tint, 16.0);
        } else {
            backdrop::set(st.back, wpx as f32, hpx as f32, raio() * k, tint);
        }
        backdrop::fade(st.back, mo.fade, mo.scale, wpx as f32 / 2.0, 0.0);
    }
}
fn fechar() {
    let st = s();
    if !st.open {
        return;
    }
    st.open = false;
    st.closed_at = unsafe { GetTickCount() };
    st.hover = false;
    ui::frame_clock(st.wnd, WM_BAT_FRAME, false);
    unsafe {
        let _ = ShowWindow(st.wnd, SW_HIDE);
        let _ = ShowWindow(st.back, SW_HIDE);
    }
    // apaga a imagem velha enquanto a janela está escondida, como no painel do Wi-Fi: ela guardava o painel inteiro e o
    // vidro com opacidade total, e o DWM podia mostrá-los por um quadro na próxima abertura (o painel "abre, fecha e abre
    // de novo")
    ui::gpu_limpa(&mut st.s);
    backdrop::fade(st.back, 0.0, 1.0, 0.0, 0.0);
    menubar::sound_changed(false); // redesenha a barra: o destaque do item sai
}
fn abrir_ajustes() {
    fechar();
    shell::open_settings("energia");
}

/// releitura da energia com o painel aberto (o win_painel usa outros números)
const TIMER_LEITURA: usize = 0x4241;
unsafe extern "system" fn proc_(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    let st = s();
    let k = ui::scale(h);
    let (px, py) = (get_x_lparam(l) as f32 / k, get_y_lparam(l) as f32 / k);
    match m {
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            BeginPaint(h, &mut ps);
            let _ = EndPaint(h, &ps);
            paint();
            LRESULT(0)
        }
        WM_BAT_FRAME => {
            ui::frame_ack(h, WM_BAT_FRAME);
            paint();
            if anim::painel_barra(anim::now() - st.open_at).done {
                ui::frame_clock(h, WM_BAT_FRAME, false);
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            if in_rect(&st.ajustes, px, py) {
                abrir_ajustes();
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
            let _ = TrackMouseEvent(&mut t);
            let hv = in_rect(&st.ajustes, px, py);
            if hv != st.hover {
                st.hover = hv;
                paint();
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            if st.hover {
                st.hover = false;
                paint();
            }
            LRESULT(0)
        }
        WM_TIMER if w_.0 == TIMER_LEITURA => {
            // aberto: o carregador ligado/desligado e a porcentagem mudam na hora (issue #558), não só na próxima abertura
            if !st.open {
                let _ = KillTimer(h, TIMER_LEITURA);
            } else {
                let mut ps = SYSTEM_POWER_STATUS::default();
                if GetSystemPowerStatus(&mut ps).is_ok() {
                    let (pct, car) = ((ps.BatteryLifePercent as i32).min(100), ps.ACLineStatus == 1);
                    if pct != st.pct || car != st.carregador {
                        st.pct = pct;
                        st.carregador = car;
                        paint();
                    }
                }
            }
            LRESULT(0)
        }
        WM_TIMER if w_.0 == T_AMOSTRA => {
            if !seq() {
                // trocou de tema: o menu de antes não mostra os apps, a varredura para
                let _ = KillTimer(h, T_AMOSTRA);
                st.amostrando = false;
                st.amostra_velha = None;
                st.amostra_nova = None;
                return LRESULT(0);
            }
            st.amostra_velha = st.amostra_nova.take();
            st.amostra_nova = Some(amostrar());
            LRESULT(0)
        }
        WM_TIMER => {
            let _ = crate::win_painel::timer(h, w_.0);
            LRESULT(0)
        }
        WM_SYSKEYDOWN if crate::win_painel::tecla(h, w_.0 as u16, fechar) => LRESULT(0),
        WM_KEYDOWN => {
            let vk = VIRTUAL_KEY(w_.0 as u16);
            if crate::win_painel::tecla(h, vk.0, fechar) {
                // a tecla Windows: o gancho fica sabendo e a frente sai do painel (ver win_painel)
            } else if vk == VK_ESCAPE {
                fechar();
            } else if vk == VK_RETURN {
                abrir_ajustes();
            }
            LRESULT(0)
        }
        WM_ACTIVATE => {
            if loword(w_.0) == WA_INACTIVE && !crate::win_painel::segurando() {
                fechar();
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(h, m, w_, l),
    }
}
unsafe extern "system" fn back_proc(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    if m == WM_MOUSEACTIVATE {
        return LRESULT(MA_NOACTIVATE as isize);
    }
    DefWindowProcW(h, m, w_, l)
}

// ================= API
/// a janela do painel na frente e o vidro do Shell atrás (como o painel do Tempo)
pub fn create(hi: HINSTANCE) -> bool {
    let st = s();
    unsafe {
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc_), hInstance: hi, lpszClassName: w!("ShellBateriaPainel"), hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), ..Default::default() });
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(back_proc), hInstance: hi, lpszClassName: w!("ShellBateriaFundo"), ..Default::default() });
        st.wnd = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP, w!("ShellBateriaPainel"), w!("Bateria"), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).unwrap_or_default();
        st.back = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_NOREDIRECTIONBITMAP, w!("ShellBateriaFundo"), w!(""), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).unwrap_or_default();
        if st.wnd.0.is_null() || st.back.0.is_null() {
            return false;
        }
        st.glass = backdrop::attach(st.back);
        let mut corner: u32 = 1;
        if !st.glass {
            // sem a Composição: acrílico do Windows com o canto do DWM
            let _ = DestroyWindow(st.back);
            st.back = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT, w!("ShellBateriaFundo"), w!(""), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).unwrap_or_default();
            corner = 2;
            ui::acrylic(st.back, if ui::dark() { 0x6020_1E1E } else { 0x70F4_F4F4 });
        }
        let c1: u32 = 1;
        let none: u32 = 0xFFFF_FFFE;
        let _ = DwmSetWindowAttribute(st.back, DWMWINDOWATTRIBUTE(33), &corner as *const _ as *const _, 4);
        let _ = DwmSetWindowAttribute(st.wnd, DWMWINDOWATTRIBUTE(33), &c1 as *const _ as *const _, 4);
        let _ = DwmSetWindowAttribute(st.back, DWMWINDOWATTRIBUTE(34), &none as *const _ as *const _, 4);
        let _ = DwmSetWindowAttribute(st.wnd, DWMWINDOWATTRIBUTE(34), &none as *const _ as *const _, 4);
    }
    st.s.hwnd = st.wnd;
    // uma amostra só (a base da primeira abertura); o relógio de 2 min liga quando o menu abre (ver toggle), para quem
    // não tem bateria ou não usa o Sequoia não varrer os processos à toa
    if seq() && tem_bateria() {
        st.amostra_nova = Some(amostrar());
    }
    apps::ours().push(st.wnd);
    apps::ours().push(st.back);
    true
}
pub fn is_open() -> bool {
    s().open
}
/// clique no item da bateria (`item`: onde ele está na tela): abre ou fecha o painel
pub fn toggle(item: RECT) {
    let st = s();
    if st.open {
        fechar();
        return;
    }
    if unsafe { GetTickCount() }.wrapping_sub(st.closed_at) < 300 {
        return; // o clique no item acabou de fechar o painel (perdeu o foco)
    }
    if st.wnd.0.is_null() {
        shell::open_settings("energia"); // sem a janela: direto os ajustes
        return;
    }
    // a bateria de agora (a mesma leitura da barra)
    let mut ps = SYSTEM_POWER_STATUS::default();
    unsafe {
        if GetSystemPowerStatus(&mut ps).is_ok() {
            st.pct = (ps.BatteryLifePercent as i32).min(100);
            st.carregador = ps.ACLineStatus == 1;
        }
    }
    if seq() && !st.amostrando && tem_bateria() {
        if st.amostra_nova.is_none() {
            st.amostra_nova = Some(amostrar());
        }
        unsafe {
            let _ = SetTimer(st.wnd, T_AMOSTRA, AMOSTRA_MS, None);
        }
        st.amostrando = true;
    }
    st.minutos = if seq() && st.carregador { minutos_para_carregar() } else { None };
    st.energia = if seq() { apps_com_energia() } else { Vec::new() };
    st.open = true;
    st.open_at = anim::now();
    st.hover = false;
    let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe {
        let _ = GetMonitorInfoW(MonitorFromPoint(POINT { x: item.left, y: item.bottom }, MONITOR_DEFAULTTONEAREST), &mut mi);
    }
    let k = ui::scale_mon(unsafe { MonitorFromPoint(POINT { x: item.left, y: item.bottom }, MONITOR_DEFAULTTONEAREST) });
    let (w_, h) = ((larg() * k).round() as i32, (altura() * k).round() as i32);
    // Sequoia (print do Mac): sem lugar à direita, o menu fica com a borda direita na do fundo do item; e começa logo
    // embaixo da barra
    let mut x0 = item.left;
    if seq() && x0 + w_ > mi.rcMonitor.right {
        x0 = item.right - w_;
    }
    let x = x0.min(mi.rcMonitor.right - w_ - (5.0 * k) as i32).max(mi.rcMonitor.left + (5.0 * k) as i32);
    let mut y = item.bottom + ((if liquid::on() { 3.0 } else if seq() { 0.0 } else { 1.0 }) * k).round() as i32;
    if menubar::embaixo() {
        y = mi.rcMonitor.top.max(item.top - h - (6.0 * k).round() as i32); // abre para cima
    }
    // posicionar sem mostrar -> desenhar -> mostrar, como no painel do Wi-Fi: mostrada antes de desenhar, a janela
    // escondida mostrava por um instante a imagem da última abertura (o painel inteiro) e só depois a animação começava
    // do pequeno; parecia que o painel abria, fechava e abria de novo
    unsafe {
        let _ = SetWindowPos(st.back, HWND_TOPMOST, x, y, w_, h, SWP_NOACTIVATE);
        let _ = SetWindowPos(st.wnd, HWND_TOPMOST, x, y, w_, h, SWP_NOACTIVATE);
    }
    paint();
    unsafe {
        let _ = SetWindowPos(st.back, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
        let _ = SetWindowPos(st.wnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW);
        let _ = SetForegroundWindow(st.wnd);
        let _ = SetFocus(st.wnd);
    }
    ui::frame_clock(st.wnd, WM_BAT_FRAME, true);
    unsafe {
        SetTimer(st.wnd, TIMER_LEITURA, 1000, None);
    }
    menubar::sound_changed(false); // redesenha a barra: o destaque do item
}

/// há bateria no PC (BatteryFlag 128 = sem bateria, 255 = desconhecido)
fn tem_bateria() -> bool {
    let mut ps = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut ps).is_ok() && ps.BatteryFlag != 128 && ps.BatteryFlag != 255 }
}

/// carregando: os minutos até a carga completa, pela capacidade que falta e a taxa de carga que a bateria informa (todas
/// somadas); None se a bateria não informa a taxa ou só dá a carga relativa
fn minutos_para_carregar() -> Option<u32> {
    #[repr(C)]
    #[derive(Default)]
    struct Consulta {
        tag: u32,
        nivel: i32,
        taxa: i32,
    }
    #[repr(C)]
    #[derive(Default)]
    struct Info {
        capacidades: u32,
        tecnologia: u8,
        reservado: [u8; 3],
        quimica: [u8; 4],
        projetada: u32,
        cheia: u32,
        alerta1: u32,
        alerta2: u32,
        vies: u32,
        ciclos: u32,
    }
    #[repr(C)]
    #[derive(Default)]
    struct Espera {
        tag: u32,
        tempo: u32,
        estado: u32,
        baixa: u32,
        alta: u32,
    }
    #[repr(C)]
    #[derive(Default)]
    struct Estado {
        estado: u32,
        capacidade: u32,
        tensao: u32,
        taxa: i32,
    }
    const IOCTL_TAG: u32 = 0x0029_4040;
    const IOCTL_INFO: u32 = 0x0029_4044;
    const IOCTL_ESTADO: u32 = 0x0029_404C;
    const CARREGANDO: u32 = 4;
    const RELATIVA: u32 = 0x4000_0000;
    let guid = GUID::from_u128(0x72631e54_78a4_11d0_bcf7_00aa00b7b32a); // GUID_DEVICE_BATTERY
    let (mut falta, mut taxa, mut alguma) = (0u64, 0u64, false);
    unsafe {
        let Ok(hd) = SetupDiGetClassDevsW(Some(&guid), PCWSTR::null(), None, DIGCF_PRESENT | DIGCF_DEVICEINTERFACE) else { return None };
        for i in 0..8u32 {
            let mut did = SP_DEVICE_INTERFACE_DATA { cbSize: std::mem::size_of::<SP_DEVICE_INTERFACE_DATA>() as u32, ..Default::default() };
            if SetupDiEnumDeviceInterfaces(hd, None, &guid, i, &mut did).is_err() {
                break;
            }
            let mut req = 0u32;
            let _ = SetupDiGetDeviceInterfaceDetailW(hd, &did, None, 0, Some(&mut req), None);
            if req as usize <= std::mem::size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() {
                continue;
            }
            let mut raw = vec![0u64; (req as usize).div_ceil(8)];
            let det = raw.as_mut_ptr() as *mut SP_DEVICE_INTERFACE_DETAIL_DATA_W;
            (*det).cbSize = std::mem::size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;
            if SetupDiGetDeviceInterfaceDetailW(hd, &did, Some(det), req, None, None).is_err() {
                continue;
            }
            let path = PCWSTR(std::ptr::addr_of!((*det).DevicePath) as *const u16);
            let Ok(hb) = CreateFileW(path, (GENERIC_READ | GENERIC_WRITE).0, FILE_SHARE_READ | FILE_SHARE_WRITE, None, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, None) else { continue };
            let mut n = 0u32;
            let espera = 0u32;
            let mut tag = 0u32;
            let ok_tag = DeviceIoControl(hb, IOCTL_TAG, Some(&espera as *const _ as *const _), 4, Some(&mut tag as *mut _ as *mut _), 4, Some(&mut n), None).is_ok() && tag != 0;
            let mut info = Info::default();
            let mut est = Estado::default();
            let q = Consulta { tag, nivel: 0, taxa: 0 }; // BatteryInformation
            let ok = ok_tag
                && DeviceIoControl(hb, IOCTL_INFO, Some(&q as *const _ as *const _), std::mem::size_of::<Consulta>() as u32, Some(&mut info as *mut _ as *mut _), std::mem::size_of::<Info>() as u32, Some(&mut n), None).is_ok()
                && DeviceIoControl(hb, IOCTL_ESTADO, Some(&Espera { tag, ..Default::default() } as *const _ as *const _), std::mem::size_of::<Espera>() as u32, Some(&mut est as *mut _ as *mut _), std::mem::size_of::<Estado>() as u32, Some(&mut n), None).is_ok();
            let _ = CloseHandle(hb);
            if !ok || info.capacidades & RELATIVA != 0 || info.cheia == 0 || info.cheia == u32::MAX || est.capacidade == u32::MAX {
                continue;
            }
            if est.estado & CARREGANDO != 0 && est.taxa > 0 && est.taxa != i32::MIN {
                taxa += est.taxa as u64;
            }
            falta += info.cheia.saturating_sub(est.capacidade) as u64;
            alguma = true;
        }
        let _ = SetupDiDestroyDeviceInfoList(hd);
    }
    if !alguma || taxa == 0 || falta == 0 {
        return None;
    }
    // mWh / mW = horas
    Some(((falta * 60 + taxa / 2) / taxa).max(1) as u32)
}
/// o tempo de processador de cada .exe agora (todos os processos dele somados)
fn amostrar() -> Amostra {
    let mut a = Amostra { quando: unsafe { GetTickCount() }, cpu: HashMap::new() };
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return a };
        let mut pe = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut ok = Process32FirstW(snap, &mut pe).is_ok();
        while ok {
            let n = pe.szExeFile.iter().position(|&c| c == 0).unwrap_or(pe.szExeFile.len());
            let exe = String::from_utf16_lossy(&pe.szExeFile[..n]).to_lowercase();
            if pe.th32ProcessID != 0 && !exe.is_empty() {
                if let Ok(hp) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pe.th32ProcessID) {
                    let (mut c, mut e, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
                    if GetProcessTimes(hp, &mut c, &mut e, &mut k, &mut u).is_ok() {
                        let t = |f: FILETIME| ((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64;
                        *a.cpu.entry(exe).or_default() += t(k) + t(u);
                    }
                    let _ = CloseHandle(hp);
                }
            }
            ok = Process32NextW(snap, &mut pe).is_ok();
        }
        let _ = CloseHandle(snap);
    }
    a
}
/// os apps abertos que usaram em média pelo menos ENERGIA_MIN de um núcleo desde a amostra mais velha (2 a 4 min antes;
/// logo depois de o Shell abrir, a primeira)
fn apps_com_energia() -> Vec<(String, u32, u32, Vec<u8>)> {
    let st = s();
    let agora = amostrar();
    let Some(antes) = st.amostra_velha.as_ref().or(st.amostra_nova.as_ref()) else { return Vec::new() };
    let ms = agora.quando.wrapping_sub(antes.quando);
    if ms < 10_000 {
        return Vec::new();
    }
    let mut lista: Vec<(f64, String, u32, u32, Vec<u8>)> = Vec::new();
    for a in apps::list().iter_mut() {
        if a.wins.is_empty() || a.finder || a.exe.is_empty() {
            continue;
        }
        let nome = a.exe.rsplit(['\\', '/']).next().unwrap_or("").to_lowercase();
        let (Some(t1), Some(t0)) = (agora.cpu.get(&nome), antes.cpu.get(&nome)) else { continue };
        let nucleos = t1.saturating_sub(*t0) as f64 / (ms as f64 * 10_000.0);
        if nucleos >= ENERGIA_MIN && !lista.iter().any(|x| x.1 == a.name) {
            apps::ensure_icon(a, 32); // o ícone de 16 pt (32 px a 200%)
            lista.push((nucleos, a.name.clone(), a.iw, a.ih, a.icon.clone()));
        }
    }
    lista.sort_by(|x, y| y.0.partial_cmp(&x.0).unwrap_or(std::cmp::Ordering::Equal));
    lista.into_iter().take(ENERGIA_MAX_APPS).map(|(_, n, w_, h, i)| (n, w_, h, i)).collect()
}
