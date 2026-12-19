//! O menu do Foco da barra de menus (barra_foco), como o do macOS: o título "Foco" em negrito, a linha do Não Perturbe
//! com o círculo da lua (cinza desligado, índigo ligado) e, embaixo, alinhados com o nome, "Por 1 hora" e "Até esta
//! noite"; depois um separador e "Ajustes de Foco…". As medidas saíram de um print do Mac. O vidro, a abertura e o
//! fechamento (perde o foco, Esc, clique de novo no item) são os do painel do Tempo (clima_barra.rs).
#![allow(dead_code)]

use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Direct2D::Common::*;
use comum::windows::Win32::Graphics::Direct2D::*;
use comum::windows::Win32::Graphics::DirectWrite::*;
use comum::windows::Win32::Graphics::Dwm::*;
use comum::windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST, PAINTSTRUCT};
use comum::windows::Win32::System::SystemInformation::GetTickCount;
use comum::windows::Win32::UI::Controls::WM_MOUSELEAVE;
use comum::windows::Win32::UI::Input::KeyboardAndMouse::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

use crate::{anim, apps, backdrop, central, liquid, menubar, shell, ui};

// medidas (pt) do print do Mac: margem de 13 à esquerda (título, separadores e o círculo), o texto das linhas a 47
const LARG: f32 = 295.0;
const M: f32 = 13.0;
const TXT: f32 = 47.0;
const TITULO_H: f32 = 36.0; // o título "Foco"
const DND_H: f32 = 44.0; // a linha do círculo
const LINHA_H: f32 = 25.0; // "Por 1 hora", "Até esta noite"
const SEP_GAP: f32 = 7.0; // de cada lado de um separador
const AJ_H: f32 = 28.0; // "Ajustes de Foco…"
const FUNDO: f32 = 5.0;
const R_CIRC: f32 = 11.0;
const INDIGO: Cor = Cor { r: 0.37, g: 0.36, b: 0.90, a: 1.0 };
// Sequoia (macOS 15, medido em pt a partir da borda de fora): 299 de largura; título numa faixa de 43; o círculo de 26
// com o centro a 20,5 do separador; desligado, só "Ajustes de Foco…" embaixo (119 no total); ligado, "Ativado" embaixo
// do título, as durações numa faixa mais escura de ponta a ponta (54, entre duas linhas inteiras) e 177 no total
const S_LARG: f32 = 299.0;
const S_M: f32 = 15.0;
const S_TXT: f32 = 49.0;
const S_TIT: f32 = 43.0;
const S_DND: f32 = 41.0;
const S_FAIXA: f32 = 54.0;
const S_R: f32 = 13.0;
const S_ALT_DESLIGADO: f32 = 119.0;
const S_ALT_LIGADO: f32 = 177.0;
const WM_FB_FRAME: u32 = WM_APP + 94;

#[derive(Clone, Copy, PartialEq)]
enum Alvo {
    Dnd,
    Hora,
    Noite,
    Ajustes,
}
#[derive(Default)]
struct S {
    wnd: HWND,
    back: HWND,
    s: ui::GpuSurface,
    glass: bool,
    open: bool,
    open_at: f64,
    closed_at: u32,
    hover: Option<Alvo>,
    hits: Vec<(Alvo, RectF)>,
    // Sequoia: a troca do Não Perturbe anima a altura (as durações abrem e fecham), como no macOS 15
    troca_at: f64,
    troca_de: f32,
    troca_para: f32,
}
static SS: Global<Option<S>> = Global::new(None);
fn s() -> &'static mut S {
    SS.get().get_or_insert_with(S::default)
}

struct Pal {
    tint: Cor,
    text: Cor,
    text2: Cor,
    sep: Cor,
    hover: Cor,
    circ: Cor,
}
fn colors() -> Pal {
    if ui::dark() {
        return Pal { tint: crate::som::colors().tint, text: col(1.0, 1.0, 1.0, 0.95), text2: col(1.0, 1.0, 1.0, 0.55), sep: col(1.0, 1.0, 1.0, 0.20), hover: col(1.0, 1.0, 1.0, 0.10), circ: col(1.0, 1.0, 1.0, 0.16) };
    }
    Pal { tint: crate::som::colors().tint, text: col(0.0, 0.0, 0.0, 0.86), text2: col(0.0, 0.0, 0.0, 0.50), sep: col(0.0, 0.0, 0.0, 0.10), hover: col(0.0, 0.0, 0.0, 0.07), circ: col(0.0, 0.0, 0.0, 0.09) }
}
fn raio() -> f32 {
    crate::som::menu_r()
}
/// o Sequoia segue o menu do macOS 15 medido (ver paint_seq); os outros temas ficam com o desenho anterior
/// modo foto: o estado do Não Perturbe escolhido na linha de comando (em vez do do Windows)
static FOTO_LIGADO: Global<Option<bool>> = Global::new(None);
fn ligado() -> bool {
    (*FOTO_LIGADO.get()).unwrap_or_else(central::foco_ligado)
}
fn seq() -> bool {
    comum::tema::sequoia() && !comum::tema::system1() && !liquid::on()
}
fn larg() -> f32 {
    if seq() {
        S_LARG
    } else {
        LARG
    }
}
// a troca leva 300 ms, rápida no começo e lenta no fim (medido quadro a quadro no macOS 15)
const TROCA_MS: f64 = 300.0;
fn troca_t() -> f64 {
    ((anim::now() - s().troca_at) / TROCA_MS).clamp(0.0, 1.0)
}
/// 0 = o desenho desligado, 1 = o ligado; no meio da troca, o caminho entre os dois
fn prog() -> f32 {
    let st = s();
    if st.troca_at > 0.0 && troca_t() < 1.0 {
        let e = 1.0 - (1.0 - troca_t() as f32).powi(3);
        return st.troca_de + (st.troca_para - st.troca_de) * e;
    }
    if ligado() {
        1.0
    } else {
        0.0
    }
}
fn lerp(a: f32, b: f32, p: f32) -> f32 {
    a + (b - a) * p
}
fn altura() -> f32 {
    if seq() {
        return lerp(S_ALT_DESLIGADO, S_ALT_LIGADO, prog()).round();
    }
    TITULO_H + 1.0 + SEP_GAP + DND_H + 2.0 * LINHA_H + SEP_GAP + 1.0 + SEP_GAP + AJ_H + FUNDO
}
fn sc() -> f32 {
    ui::scale(s().wnd)
}
fn agora() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}
unsafe fn text(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, t: &str, r: RectF, tf: &IDWriteTextFormat, c: Cor) {
    br.SetColor(&c);
    dc.DrawText(&w(t), tf, &r, br, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
}
fn layer(dc: &ID2D1DeviceContext, op: f32) {
    let lp = D2D1_LAYER_PARAMETERS1 { contentBounds: rf(-1e7, -1e7, 1e7, 1e7), geometricMask: std::mem::ManuallyDrop::new(None), maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, maskTransform: mat::ident(), opacity: op, opacityBrush: std::mem::ManuallyDrop::new(None), layerOptions: D2D1_LAYER_OPTIONS1_NONE };
    unsafe { dc.PushLayer(&lp, None) };
}

unsafe fn paint_seq(dc: &ID2D1DeviceContext, fade: f32) {
    let st = s();
    let (mw, h, r) = (S_LARG, altura(), raio());
    let dark = ui::dark();
    // o fundo é o mesmo vidro do menu do Som (no Mac os dois são o mesmo material); por cima, as cores medidas no
    // macOS 15 (sobre o fundo 4B no escuro e C6 no claro) como transparências: linhas, faixa das durações, realce (na
    // faixa, outro), o círculo desligado com o mouse, a borda de dentro, o texto, o "Ativado" e a lua
    let g = |v: u32| col(v as f32 / 255.0, v as f32 / 255.0, v as f32 / 255.0, 1.0);
    let hex = |v: u32| col(((v >> 16) & 255) as f32 / 255.0, ((v >> 8) & 255) as f32 / 255.0, (v & 255) as f32 / 255.0, 1.0);
    let w_ = |a: f32| col(1.0, 1.0, 1.0, a);
    let k_ = |a: f32| col(0.0, 0.0, 0.0, a);
    let (linha, faixa, realce_c, realce_faixa, circ_hover, borda, txt, txt2, lua_off, lua_on) = if dark {
        (w_(0.19), w_(0.11), w_(0.19), w_(0.22), w_(0.39), w_(0.20), g(0xED), g(0xC7), g(0xEA), hex(0x5E5CE6))
    } else {
        (k_(0.125), k_(0.066), k_(0.125), k_(0.135), k_(0.25), w_(0.05), g(0x1E), g(0x47), g(0x2E), hex(0x5856D6))
    };
    let Ok(br) = dc.CreateSolidColorBrush(&txt, None) else { return };
    let rt: ID2D1RenderTarget = dc.cast().unwrap();
    let all = rf(0.0, 0.0, mw, h);
    // na foto, o vidro desenhado como o do menu do Som
    if ui::foto().is_some() {
        backdrop::foto_vidro(dc, all, r, colors().tint);
    }
    layer(dc, fade);
    if !st.glass && ui::foto().is_none() {
        br.SetColor(&if dark { col(0.17, 0.17, 0.18, 0.80) } else { col(0.965, 0.965, 0.965, 0.80) });
        dc.FillRoundedRectangle(&rr(all, r, r), &br);
    }
    st.hits.clear();
    let px = 1.0 / sc();
    let sep = |x0: f32, x1: f32, y: f32| {
        br.SetColor(&linha);
        dc.FillRectangle(&rf(x0, y, x1, y + px), &br);
    };
    let left = DWRITE_TEXT_ALIGNMENT_LEADING;
    let tf_tit = ui::format(13.0, DWRITE_FONT_WEIGHT_BOLD, false, left);
    let tf = ui::format(13.0, DWRITE_FONT_WEIGHT_NORMAL, false, left);
    let tf_sub = ui::format(11.0, DWRITE_FONT_WEIGHT_REGULAR, false, left);
    // o realce: 8 pt para dentro de cada lado, cantos de 6; a área do clique é a linha inteira
    let mut realce = |a: Alvo, linha_r: RectF, top: f32, bottom: f32, c: Cor| {
        st.hits.push((a, linha_r));
        if st.hover == Some(a) {
            br.SetColor(&c);
            dc.FillRoundedRectangle(&rr(rf(8.0, top, mw - 8.0, bottom), 6.0, 6.0), &br);
        }
    };
    let on = ligado();
    let ate: u64 = shell::setting("foco_ate", "0").parse().unwrap_or(0);
    let p = prog();
    // o título: desligado, no meio da faixa; ligado, sobe e "Ativado" aparece embaixo dele
    text(dc, &br, &tr("Foco"), rf(S_M, lerp(1.0, 7.0, p), mw - S_M, lerp(S_TIT + 1.0, 24.0, p)), &tf_tit, txt);
    if p > 0.0 {
        text(dc, &br, &tr("Ativado"), rf(S_M, 25.0, mw - S_M, 40.0), &tf_sub, col(txt2.r, txt2.g, txt2.b, p));
    }
    let mut y = S_TIT;
    sep(S_M, mw - S_M + 1.0, y);
    y += 1.0;
    // o Não Perturbe (realce de 32, 5 abaixo da linha): ligado, o círculo branco com a lua índigo; desligado, o
    // círculo da cor das linhas (muda na hora, sem esperar a animação)
    realce(Alvo::Dnd, rf(0.0, y, mw, y + S_DND), y + 5.0, y + 37.0, realce_c);
    let (cx, cy) = (S_M + S_R, y + 20.5);
    // desligado, com o mouse em cima o círculo fica mais forte (91 sobre 4B no escuro, 94 sobre C6 no claro)
    let circ_off = if st.hover == Some(Alvo::Dnd) { circ_hover } else { linha };
    br.SetColor(&if on { g(0xFF) } else { circ_off });
    dc.FillEllipse(&ell(pt(cx, cy), S_R, S_R), &br);
    br.SetColor(&if on { lua_on } else { lua_off });
    let bb: ID2D1Brush = br.cast().unwrap();
    let _ = comum::simbolo::draw(&rt, "moon.fill", rf(cx - 7.5, cy - 7.5, cx + 7.5, cy + 7.5), &bb);
    if on && ate > 0 {
        text(dc, &br, &tr("Não Perturbe"), rf(S_TXT, cy - 16.0, mw - S_M, cy + 1.0), &tf, txt);
        text(dc, &br, &format!("{} {}", tr("Até"), menubar::foco_hora(ate)), rf(S_TXT, cy + 1.0, mw - S_M, cy + 15.0), &tf_sub, txt2);
    } else {
        text(dc, &br, &tr("Não Perturbe"), rf(S_TXT, cy - 9.0, mw - S_M, cy + 11.0), &tf, txt);
    }
    y += S_DND;
    // a linha de cima da faixa: desligado, o separador recuado 1 abaixo; ligado, a linha inteira
    let ly = lerp(y + 1.0, y, p);
    sep(lerp(S_M, 0.0, p), lerp(mw - S_M + 1.0, mw, p), ly);
    // a linha de baixo acompanha a borda de baixo (33 acima dela desligado, 37 ligado); entre as duas, a faixa
    let yb = h - lerp(33.0, 37.0, p);
    if p > 0.0 && yb > ly + 1.0 {
        let (f0, f1) = (ly + 1.0, yb);
        br.SetColor(&faixa);
        dc.FillRectangle(&rf(0.0, f0, mw, f1), &br);
        dc.PushAxisAlignedClip(&rf(0.0, f0, mw, f1), D2D1_ANTIALIAS_MODE_ALIASED);
        let (_, manha) = menubar::foco_fim_noite();
        for (a, t, c) in [(Alvo::Hora, "Por 1 hora", 16.0), (Alvo::Noite, if manha { "Até amanhã de manhã" } else { "Até esta noite" }, 38.0)] {
            let yc = y + 1.0 + c;
            if p >= 1.0 {
                realce(a, rf(0.0, yc - 11.0, mw, yc + 11.0), yc - 11.0, yc + 11.0, realce_faixa);
            }
            // os nomes clareiam junto com a abertura, como no Mac
            text(dc, &br, &tr(t), rf(S_TXT, yc - 11.0, mw - S_M, yc + 11.0), &tf, col(txt.r, txt.g, txt.b, p));
        }
        dc.PopAxisAlignedClip();
        sep(0.0, mw, yb);
    }
    // "Ajustes de Foco…": o realce de 22 a 5 do separador desligado, a 9 da linha ligado
    let ya = yb + 1.0 + lerp(5.0, 9.0, p);
    realce(Alvo::Ajustes, rf(0.0, yb + 1.0, mw, h), ya, ya + 22.0, realce_c);
    text(dc, &br, &tr("Ajustes de Foco…"), rf(S_M, ya, mw - S_M, ya + 22.0), &tf, txt);
    // a borda: a escura de fora e a clara de dentro (6F no escuro, C9 no claro)
    br.SetColor(&if dark { col(0.0, 0.0, 0.0, 0.45) } else { col(0.0, 0.0, 0.0, 0.12) });
    dc.DrawRoundedRectangle(&rr(rf(0.5, 0.5, mw - 0.5, h - 0.5), r, r), &br, 1.0, None);
    br.SetColor(&borda);
    dc.DrawRoundedRectangle(&rr(rf(1.5, 1.5, mw - 1.5, h - 1.5), r - 1.0, r - 1.0), &br, 1.0, None);
    dc.PopLayer();
}
unsafe fn paint_on(dc: &ID2D1DeviceContext, fade: f32) {
    if seq() {
        return paint_seq(dc, fade);
    }
    let st = s();
    let (mw, h, r) = (LARG, altura(), raio());
    let p = colors();
    let dark = ui::dark();
    let Ok(br) = dc.CreateSolidColorBrush(&p.text, None) else { return };
    let rt: ID2D1RenderTarget = dc.cast().unwrap();
    let all = rf(0.0, 0.0, mw, h);
    layer(dc, fade);
    if !st.glass {
        br.SetColor(&if dark { col(0.17, 0.17, 0.18, 0.80) } else { col(0.965, 0.965, 0.965, 0.80) });
        dc.FillRoundedRectangle(&rr(all, r, r), &br);
    }
    if liquid::on() {
        liquid::rim0(&rt, all, r, dark);
    } else {
        br.SetColor(&if dark { col(0.0, 0.0, 0.0, 0.45) } else { col(0.0, 0.0, 0.0, 0.12) });
        dc.DrawRoundedRectangle(&rr(rf(0.5, 0.5, mw - 0.5, h - 0.5), r, r), &br, 1.0, None);
        br.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.14) } else { col(1.0, 1.0, 1.0, 0.5) });
        dc.DrawRoundedRectangle(&rr(rf(1.5, 1.5, mw - 1.5, h - 1.5), r - 1.0, r - 1.0), &br, 1.0, None);
    }
    st.hits.clear();
    let px = 1.0 / sc();
    let sep = |y: f32| {
        br.SetColor(&p.sep);
        dc.FillRectangle(&rf(M, y, mw - M, y + px), &br);
    };
    let left = DWRITE_TEXT_ALIGNMENT_LEADING;
    let tf_tit = ui::format(13.0, DWRITE_FONT_WEIGHT_BOLD, false, left);
    let tf = ui::format(13.0, DWRITE_FONT_WEIGHT_NORMAL, false, left);
    let tf_sub = ui::format(11.0, DWRITE_FONT_WEIGHT_REGULAR, false, left);
    // o realce das linhas: a faixa arredondada de ponta a ponta, 5 pt para dentro (como nos menus da barra)
    let mut realce = |a: Alvo, top: f32, bottom: f32| {
        let rc = rf(5.0, top, mw - 5.0, bottom);
        st.hits.push((a, rc));
        if st.hover == Some(a) {
            br.SetColor(&p.hover);
            dc.FillRoundedRectangle(&rr(rc, 6.0, 6.0), &br);
        }
    };
    // o título
    text(dc, &br, &tr("Foco"), rf(M, 0.0, mw - M, TITULO_H), &tf_tit, p.text);
    let mut y = TITULO_H;
    sep(y);
    y += 1.0 + SEP_GAP;
    // o Não Perturbe: o círculo (índigo com a lua branca quando ligado) e o nome; com hora para acabar, ela embaixo
    let on = central::foco_ligado();
    let ate: u64 = shell::setting("foco_ate", "0").parse().unwrap_or(0);
    realce(Alvo::Dnd, y, y + DND_H);
    let (cx, cy) = (M + R_CIRC, y + DND_H / 2.0);
    br.SetColor(&if on { INDIGO } else { p.circ });
    dc.FillEllipse(&ell(pt(cx, cy), R_CIRC, R_CIRC), &br);
    br.SetColor(&if on { col(1.0, 1.0, 1.0, 1.0) } else { p.text });
    let bb: ID2D1Brush = br.cast().unwrap();
    let _ = comum::simbolo::draw(&rt, "moon.fill", rf(cx - 6.5, cy - 6.5, cx + 6.5, cy + 6.5), &bb);
    if on && ate > 0 {
        text(dc, &br, &tr("Não Perturbe"), rf(TXT, cy - 16.0, mw - M, cy + 1.0), &tf, p.text);
        text(dc, &br, &format!("{} {}", tr("Até"), menubar::foco_hora(ate)), rf(TXT, cy + 1.0, mw - M, cy + 15.0), &tf_sub, p.text2);
    } else {
        text(dc, &br, &tr("Não Perturbe"), rf(TXT, y, mw - M, y + DND_H), &tf, p.text);
    }
    y += DND_H;
    // as durações, alinhadas com o nome
    let (_, manha) = menubar::foco_fim_noite();
    for (a, t) in [(Alvo::Hora, "Por 1 hora"), (Alvo::Noite, if manha { "Até amanhã de manhã" } else { "Até esta noite" })] {
        realce(a, y, y + LINHA_H);
        text(dc, &br, &tr(t), rf(TXT, y, mw - M, y + LINHA_H), &tf, p.text);
        y += LINHA_H;
    }
    y += SEP_GAP;
    sep(y);
    y += 1.0 + SEP_GAP;
    realce(Alvo::Ajustes, y, y + AJ_H);
    text(dc, &br, &tr("Ajustes de Foco…"), rf(M, y, mw - M, y + AJ_H), &tf, p.text);
    dc.PopLayer();
}
fn paint() {
    let st = s();
    if !st.open {
        return;
    }
    let k = sc();
    let (wpx, hpx) = ((larg() * k).round() as i32, (altura() * k).round() as i32);
    // Sequoia: a altura muda ao ligar/desligar o Não Perturbe (as durações só aparecem ligado)
    if seq() {
        let mut rc = RECT::default();
        unsafe {
            let _ = GetWindowRect(st.wnd, &mut rc);
            if rc.bottom - rc.top != hpx {
                let _ = SetWindowPos(st.back, None, 0, 0, wpx, hpx, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
                let _ = SetWindowPos(st.wnd, None, 0, 0, wpx, hpx, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
            }
        }
    }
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
    st.hover = None;
    ui::frame_clock(st.wnd, WM_FB_FRAME, false);
    unsafe {
        let _ = ShowWindow(st.wnd, SW_HIDE);
        let _ = ShowWindow(st.back, SW_HIDE);
    }
    ui::gpu_limpa(&mut st.s);
    backdrop::fade(st.back, 0.0, 1.0, 0.0, 0.0);
    menubar::sound_changed(false); // redesenha a barra: o destaque do item sai
}
fn alvo_em(x: f32, y: f32) -> Option<Alvo> {
    s().hits.iter().rev().find(|(_, r)| in_rect(r, x, y)).map(|h| h.0)
}
/// o clique numa linha: o Não Perturbe liga/desliga sem prazo (o menu fica aberto, como no Mac); as durações ligam
/// até a hora e fecham; os Ajustes abrem a página do Foco
fn escolhe(a: Alvo) {
    match a {
        Alvo::Dnd => {
            let st = s();
            let de = prog();
            shell::set_setting("foco_ate", "0");
            central::foco_definir(!central::foco_ligado());
            if seq() {
                st.troca_de = de;
                st.troca_para = if central::foco_ligado() { 1.0 } else { 0.0 };
                st.troca_at = anim::now();
                ui::frame_clock(st.wnd, WM_FB_FRAME, true);
            }
            paint();
        }
        Alvo::Hora | Alvo::Noite => {
            let ate = if a == Alvo::Hora { agora() + 3600 } else { menubar::foco_fim_noite().0 };
            shell::set_setting("foco_ate", &ate.to_string());
            central::foco_definir(true);
            fechar();
        }
        Alvo::Ajustes => {
            fechar();
            shell::open_settings("foco");
        }
    }
    menubar::sound_changed(false);
}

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
        WM_FB_FRAME => {
            ui::frame_ack(h, WM_FB_FRAME);
            paint();
            if anim::painel_barra(anim::now() - st.open_at).done && (st.troca_at == 0.0 || troca_t() >= 1.0) {
                ui::frame_clock(h, WM_FB_FRAME, false);
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            if let Some(a) = alvo_em(px, py) {
                escolhe(a);
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
            let _ = TrackMouseEvent(&mut t);
            let hv = alvo_em(px, py);
            if hv != st.hover {
                st.hover = hv;
                paint();
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            if st.hover.is_some() {
                st.hover = None;
                paint();
            }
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
/// a janela do menu na frente e o vidro do Shell atrás (como o painel do Tempo)
pub fn create(hi: HINSTANCE) -> bool {
    let st = s();
    unsafe {
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc_), hInstance: hi, lpszClassName: w!("ShellFocoPainel"), hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), ..Default::default() });
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(back_proc), hInstance: hi, lpszClassName: w!("ShellFocoFundo"), ..Default::default() });
        st.wnd = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP, w!("ShellFocoPainel"), w!("Foco"), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).unwrap_or_default();
        st.back = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_NOREDIRECTIONBITMAP, w!("ShellFocoFundo"), w!(""), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).unwrap_or_default();
        if st.wnd.0.is_null() || st.back.0.is_null() {
            return false;
        }
        st.glass = backdrop::attach(st.back);
        let mut corner: u32 = 1;
        if !st.glass {
            let _ = DestroyWindow(st.back);
            st.back = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT, w!("ShellFocoFundo"), w!(""), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).unwrap_or_default();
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
    apps::ours().push(st.wnd);
    apps::ours().push(st.back);
    true
}
/// modo foto: --painel=foco[:ligado][:dnd|hora|noite|ajustes] (o menu aberto embaixo do item, com o realce na linha)
pub fn foto(tela_w: f32, extra: &str) {
    let st = s();
    let partes: Vec<&str> = extra.split(':').collect();
    *FOTO_LIGADO.get() = Some(partes.contains(&"ligado"));
    st.open = true;
    st.open_at = anim::now() - 10_000.0;
    st.hover = partes.iter().find_map(|p| match *p {
        "dnd" => Some(Alvo::Dnd),
        "hora" => Some(Alvo::Hora),
        "noite" => Some(Alvo::Noite),
        "ajustes" => Some(Alvo::Ajustes),
        _ => None,
    });
    // ":aN": no meio da troca para ligado, N% da animação (para comparar com os quadros do Mac)
    if let Some(n) = partes.iter().find_map(|p| p.strip_prefix('a').and_then(|v| v.parse::<f64>().ok())) {
        st.troca_de = 0.0;
        st.troca_para = 1.0;
        st.troca_at = anim::now() - TROCA_MS * n / 100.0;
    }
    let k = ui::foto_scale();
    st.s.foto_pos = (((tela_w - 300.0) * k).round(), (menubar::bar_pt() * k).round());
    paint();
}
pub fn is_open() -> bool {
    s().open
}
/// clique no item do Foco (`item`: onde ele está na tela): abre ou fecha o menu
pub fn toggle(item: RECT) {
    let st = s();
    if st.open {
        fechar();
        return;
    }
    if unsafe { GetTickCount() }.wrapping_sub(st.closed_at) < 300 || st.wnd.0.is_null() {
        return; // o clique no item acabou de fechar o menu (perdeu o foco)
    }
    st.open = true;
    st.open_at = anim::now();
    st.hover = None;
    let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe {
        let _ = GetMonitorInfoW(MonitorFromPoint(POINT { x: item.left, y: item.bottom }, MONITOR_DEFAULTTONEAREST), &mut mi);
    }
    let k = ui::scale_mon(unsafe { MonitorFromPoint(POINT { x: item.left, y: item.bottom }, MONITOR_DEFAULTTONEAREST) });
    let (w_, h) = ((larg() * k).round() as i32, (altura() * k).round() as i32);
    let x = item.left.min(mi.rcMonitor.right - w_ - (5.0 * k) as i32).max(mi.rcMonitor.left + (5.0 * k) as i32);
    // Sequoia: colado na barra (medido no macOS 15)
    let mut y = item.bottom + ((if liquid::on() { 3.0 } else if seq() { 0.0 } else { 1.0 }) * k).round() as i32;
    if menubar::embaixo() {
        y = mi.rcMonitor.top.max(item.top - h - (6.0 * k).round() as i32);
    }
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
    ui::frame_clock(st.wnd, WM_FB_FRAME, true);
    menubar::sound_changed(false);
}
