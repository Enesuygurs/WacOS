//! O "Tocando Agora" da barra de menus (barra_tocando), como no macOS: o item com o símbolo de tocar num círculo abre
//! um painel com a capa, o título (até duas linhas), o artista e o álbum, a barra de progresso que se arrasta, o tempo
//! passado e a duração, e os botões anterior, tocar/pausar e próxima. Com mais de um app com mídia, os outros aparecem
//! embaixo, cada um com os botões dele. Os dados são os da Ilha (ilha.rs, GSMTC); aqui só o desenho e os cliques. As
//! medidas saíram de prints do Mac; o vidro, a abertura e o fechamento são os do menu do Foco (foco_barra.rs).

use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::Mutex;

use comum::windows::core::*;
use comum::windows::Media::Control::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Direct2D::Common::*;
use comum::windows::Win32::Graphics::Direct2D::*;
use comum::windows::Win32::Graphics::DirectWrite::*;
use comum::windows::Win32::Graphics::Dwm::*;
use comum::windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST, PAINTSTRUCT};
use comum::windows::Win32::System::Com::*;
use comum::windows::Win32::System::SystemInformation::GetTickCount;
use comum::windows::Win32::UI::Input::KeyboardAndMouse::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

use crate::{anim, apps, backdrop, central, ilha, liquid, menubar, shell, ui};

pub const AJUSTE: &str = "barra_tocando";
/// desligado até a pessoa escolher: nos Ajustes ou arrastando o módulo da Central de Controle
pub const PADRAO: &str = "0";
pub const SIMBOLO: &str = "play.circle";

// medidas (pt, a partir da borda de fora) de um print do Mac a 2x: 299 x 145, margem de 14,5, a capa de 50 e o texto a
// 74,5; as linhas do título de 16, com o bloco do texto 2 abaixo do meio da capa; a barra de 3 com o pegador de 2 x 9
const LARG: f32 = 299.0;
const ALT: f32 = 145.0;
const M: f32 = 14.5;
const CAPA: f32 = 50.0;
const R_CAPA: f32 = 2.5;
const TXT: f32 = 74.5;
const TXT_MEIO: f32 = 41.5;
const BARRA_Y: f32 = 78.0;
const TEMPO_BASE: f32 = 91.8;
const BOTOES_Y: f32 = 111.75;
/// sem mídia nenhuma (o item sempre à vista): só a linha do app Música
const ALT_VAZIO: f32 = 79.0;
/// cada um dos outros apps com mídia
const ALT_OUTRO: f32 = 56.0;
const CAPA_OUTRO: f32 = 36.0;
const MAX_OUTROS: usize = 3;

const WM_TB_FRAME: u32 = WM_APP + 94;
const WM_TB_MIDIA: u32 = WM_APP + 95;
const WM_TB_OUTROS: u32 = WM_APP + 96;
const T_PASSO: usize = 7;

#[derive(Clone, Copy, PartialEq)]
enum Alvo {
    App,
    Barra,
    Anterior,
    Tocar,
    Proxima,
    OutroApp(usize),
    OutroTocar(usize),
    OutroProxima(usize),
}
/// outro app com mídia, além do que a Ilha escolheu
#[derive(Clone, Default, PartialEq)]
struct Outro {
    aumid: String,
    titulo: String,
    artista: String,
    tocando: bool,
    pode_proxima: bool,
    aw: u32,
    ah: u32,
    capa: Vec<u8>,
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
    item: RECT,
    hits: Vec<(Alvo, RectF)>,
    f: ilha::Faixa,
    outros: Vec<Outro>,
    /// a capa já no alvo de desenho: (alvo, geração da capa, bitmap)
    bmp: Option<(usize, u32, Option<ID2D1Bitmap>)>,
    /// arrastando a barra de progresso: a fração de agora
    arrasta: Option<f32>,
    /// o segundo pedido ao soltar e quando: vale até o app contar a posição nova
    pulo: Option<(f64, f64)>,
}
static SS: Global<Option<S>> = Global::new(None);
fn s() -> &'static mut S {
    SS.get().get_or_insert_with(S::default)
}
static WND: AtomicIsize = AtomicIsize::new(0);
static OUTROS: Mutex<Vec<Outro>> = Mutex::new(Vec::new());
static OUTROS_LENDO: AtomicBool = AtomicBool::new(false);

struct Pal {
    tint: Cor,
    text: Cor,
    text2: Cor,
    sep: Cor,
    vazio: Cor,
    trilho: Cor,
    botao: Cor,
    apagado: Cor,
}
fn colors() -> Pal {
    let tint = crate::som::colors().tint;
    // no escuro, medido no Mac; no claro, os mesmos papéis em preto
    if ui::dark() {
        let b = |a: f32| col(1.0, 1.0, 1.0, a);
        return Pal { tint, text: b(0.92), text2: b(0.60), sep: b(0.19), vazio: b(0.18), trilho: b(0.29), botao: b(0.65), apagado: b(0.30) };
    }
    let p = |a: f32| col(0.0, 0.0, 0.0, a);
    Pal { tint, text: p(0.86), text2: p(0.52), sep: p(0.125), vazio: p(0.10), trilho: p(0.20), botao: p(0.70), apagado: p(0.26) }
}
fn raio() -> f32 {
    crate::som::menu_r()
}
fn altura() -> f32 {
    let st = s();
    (if st.f.has { ALT } else { ALT_VAZIO }) + st.outros.len() as f32 * ALT_OUTRO
}
fn sc() -> f32 {
    ui::scale(s().wnd)
}
/// a posição de agora: a última lida mais o tempo desde ela; logo depois de um pulo, a pedida (o app demora a contar)
fn posicao() -> f64 {
    let st = s();
    let f = &st.f;
    let agora = anim::now();
    if let Some(a) = st.arrasta {
        return a as f64 * f.len;
    }
    let viva = |pos: f64, at: f64| {
        let p = pos + if f.playing { ((agora - at) / 1000.0).max(0.0) } else { 0.0 };
        if f.len > 1.0 { p.clamp(0.0, f.len) } else { p.max(0.0) }
    };
    let lida = viva(f.pos, f.at);
    if let Some((alvo, at)) = st.pulo {
        let pedida = viva(alvo, at);
        if agora - at < 3000.0 && (lida - pedida).abs() > 1.5 {
            return pedida;
        }
        st.pulo = None;
    }
    lida
}
/// como no Mac: 03:39 e, a partir de uma hora, 1:02:03
fn tempo(seg: f64) -> String {
    let t = seg.max(0.0) as u64;
    if t >= 3600 {
        format!("{}:{:02}:{:02}", t / 3600, t / 60 % 60, t % 60)
    } else {
        format!("{:02}:{:02}", t / 60, t % 60)
    }
}
fn artista_album(artista: &str, album: &str) -> String {
    if artista.is_empty() || album.is_empty() {
        format!("{artista}{album}")
    } else {
        format!("{artista} – {album}")
    }
}

// ================= desenho
fn layer(dc: &ID2D1DeviceContext, op: f32, geo: Option<ID2D1Geometry>) {
    let lp = D2D1_LAYER_PARAMETERS1 { contentBounds: rf(-1e7, -1e7, 1e7, 1e7), geometricMask: std::mem::ManuallyDrop::new(geo), maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, maskTransform: mat::ident(), opacity: op, opacityBrush: std::mem::ManuallyDrop::new(None), layerOptions: D2D1_LAYER_OPTIONS1_NONE };
    unsafe { dc.PushLayer(&lp, None) };
}
/// o macOS aperta as letras de 13 pt em 0,07 (medido na largura do título)
unsafe fn aperta(l: &IDWriteTextLayout, n: usize, tf: &IDWriteTextFormat) {
    if tf.GetFontSize() == 13.0 {
        if let Ok(l1) = l.cast::<IDWriteTextLayout1>() {
            let _ = l1.SetCharacterSpacing(0.0, -0.07, 0.0, DWRITE_TEXT_RANGE { startPosition: 0, length: n as u32 });
        }
    }
}
/// uma linha de texto com a base em `base`; o que não cabe acaba em reticências
unsafe fn linha(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, t: &[u16], x: f32, base: f32, larg: f32, tf: &IDWriteTextFormat, c: Cor) {
    let Ok(l) = ui::dw().CreateTextLayout(t, tf, larg, 16.0) else { return };
    aperta(&l, t.len(), tf);
    let _ = l.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
    let _ = l.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
    let _ = l.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, 16.0, 13.0);
    let sinal = ui::dw().CreateEllipsisTrimmingSign(tf).ok();
    let _ = l.SetTrimming(&DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 }, sinal.as_ref());
    br.SetColor(&c);
    dc.DrawTextLayout(pt(x, base - 13.0), &l, br, D2D1_DRAW_TEXT_OPTIONS_CLIP);
}
/// quantas letras do título ficam na primeira linha (todas, se ele cabe numa só)
unsafe fn quebra(t: &[u16], larg: f32, tf: &IDWriteTextFormat) -> usize {
    let Ok(l) = ui::dw().CreateTextLayout(t, tf, larg, 100.0) else { return t.len() };
    aperta(&l, t.len(), tf);
    let _ = l.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);
    let mut linhas = vec![DWRITE_LINE_METRICS::default(); 16];
    let mut n = 0u32;
    if l.GetLineMetrics(Some(&mut linhas), &mut n).is_err() || n < 2 {
        // mais de 16 linhas também cai aqui: a primeira, então, sai cortada
        return t.len();
    }
    linhas[0].length as usize
}
unsafe fn simbolo_em(rt: &ID2D1RenderTarget, br: &ID2D1SolidColorBrush, nome: &str, cx: f32, cy: f32, w: f32, h: f32, c: Cor) {
    br.SetColor(&c);
    let bb: ID2D1Brush = br.cast().unwrap();
    let _ = comum::simbolo::draw(rt, nome, rf(cx - w / 2.0, cy - h / 2.0, cx + w / 2.0, cy + h / 2.0), &bb);
}
/// o app Música do pacote, para o painel sem mídia
fn abrir_musica() {
    let app = format!("{}\\WacOSMusic.exe", shell::dir());
    if std::path::Path::new(&app).exists() {
        shell::abrir(Some("open"), &app, "", &shell::dir(), SW_SHOWNORMAL);
    }
}
/// o ícone do app Música (o do pacote do tema)
fn icone_musica(rt: &ID2D1RenderTarget) -> Option<ID2D1Bitmap> {
    let i = Some(ui::pack_icon("Apple Music")).filter(|f| !f.is_empty()).and_then(|f| ui::load_png(&f))?;
    ui::bitmap(rt, i.w, i.h, &i.px)
}
/// o ícone do app da sessão, quando ele está aberto ou no Dock
fn icone_do_app(rt: &ID2D1RenderTarget, aumid: &str) -> Option<ID2D1Bitmap> {
    let al = aumid.to_lowercase();
    if al.is_empty() {
        return None;
    }
    let nome = |c: &str| al.len() > 4 && c.rsplit('\\').next().unwrap_or("").to_lowercase() == al;
    let a = apps::list().iter_mut().find(|a| a.id.to_lowercase() == format!("aumid:{al}") || nome(&a.id) || nome(&a.exe))?;
    apps::ensure_icon(a, 64);
    if a.icon.is_empty() {
        // ainda sendo lido: desenha de novo daqui a pouco
        unsafe { SetTimer(s().wnd, T_PASSO, 250, None) };
        return None;
    }
    ui::bitmap(rt, a.iw, a.ih, &a.icon)
}
/// a capa numa caixa de `lado`: a que não é quadrada (a de um vídeo) fica inteira, no meio de um quadrado cinza; sem
/// capa, o ícone do app no meio dele, como no Mac
unsafe fn capa(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, x: f32, y: f32, lado: f32, bmp: Option<&ID2D1Bitmap>, icone: Option<ID2D1Bitmap>, p: &Pal) {
    let rt: ID2D1RenderTarget = dc.cast().unwrap();
    let r = rf(x, y, x + lado, y + lado);
    let (cx, cy) = (x + lado / 2.0, y + lado / 2.0);
    let tam = bmp.map(|b| b.GetSize()).filter(|t| t.width > 0.0 && t.height > 0.0);
    let quadrada = tam.is_some_and(|t| (t.width / t.height - 1.0).abs() < 0.03);
    if !quadrada {
        br.SetColor(&p.vazio);
        dc.FillRoundedRectangle(&rr(r, R_CAPA, R_CAPA), br);
    }
    if let (Some(b), Some(t)) = (bmp, tam) {
        let k = lado / t.width.max(t.height);
        let (w_, h) = if quadrada { (lado, lado) } else { (t.width * k, t.height * k) };
        let d = rf(cx - w_ / 2.0, cy - h / 2.0, cx + w_ / 2.0, cy + h / 2.0);
        if let Ok(g) = ui::d2d().CreateRoundedRectangleGeometry(&rr(d, R_CAPA, R_CAPA)) {
            layer(dc, 1.0, g.cast().ok());
            dc.DrawBitmap(b, Some(&d), 1.0, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None);
            dc.PopLayer();
        }
    } else if let Some(b) = icone {
        let m = lado * 0.22; // o desenho do ícone tem 20 na capa de 50; a imagem dele, a margem de sempre em volta
        dc.DrawBitmap(&b, Some(&rf(cx - m, cy - m, cx + m, cy + m)), 1.0, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None);
    } else {
        simbolo_em(&rt, br, "music.note", cx, cy, lado * 0.4, lado * 0.4, p.text2);
    }
}
unsafe fn paint_on(dc: &ID2D1DeviceContext, fade: f32) {
    let st = s();
    let (mw, h, r) = (LARG, altura(), raio());
    let p = colors();
    let dark = ui::dark();
    let Ok(br) = dc.CreateSolidColorBrush(&p.text, None) else { return };
    let rt: ID2D1RenderTarget = dc.cast().unwrap();
    let all = rf(0.0, 0.0, mw, h);
    if ui::foto().is_some() {
        backdrop::foto_vidro(dc, all, r, p.tint);
    }
    layer(dc, fade, None);
    if !st.glass && ui::foto().is_none() {
        br.SetColor(&if dark { col(0.17, 0.17, 0.18, 0.80) } else { col(0.965, 0.965, 0.965, 0.80) });
        dc.FillRoundedRectangle(&rr(all, r, r), &br);
    }
    let left = DWRITE_TEXT_ALIGNMENT_LEADING;
    let tf_tit = ui::format(13.0, DWRITE_FONT_WEIGHT_MEDIUM, false, left);
    let tf_sub = ui::format(11.0, DWRITE_FONT_WEIGHT_NORMAL, false, left);
    let larg_txt = mw - M - TXT;
    let mut hits: Vec<(Alvo, RectF)> = Vec::new();
    let botao = |x: f32, y: f32| rf(x - 18.0, y - 18.0, x + 18.0, y + 18.0);
    let mut y0;
    if st.f.has {
        let alvo = ui::chave_alvo(&rt);
        if st.bmp.as_ref().map(|b| (b.0, b.1)) != Some((alvo, st.f.art_gen)) {
            let b = if st.f.art.is_empty() { None } else { ui::bitmap(&rt, st.f.aw, st.f.ah, &st.f.art) };
            st.bmp = Some((alvo, st.f.art_gen, b));
        }
        let b = st.bmp.as_ref().and_then(|b| b.2.clone());
        let icone = if b.is_none() { icone_do_app(&rt, &st.f.aumid) } else { None };
        capa(dc, &br, M, M, CAPA, b.as_ref(), icone, &p);
        // o título em até duas linhas (a segunda, com reticências) e, embaixo, o artista e o álbum
        let tit = w(st.f.title.trim());
        let tit = &tit[..];
        let n1 = quebra(tit, larg_txt, &tf_tit).min(tit.len());
        let sub = artista_album(st.f.artist.trim(), st.f.album.trim());
        let linhas = if n1 < tit.len() { 2.0 } else { 1.0 };
        let topo = TXT_MEIO - (linhas * 16.0 + if sub.is_empty() { 0.0 } else { 14.0 }) / 2.0;
        linha(dc, &br, &tit[..n1], TXT, topo + 13.0, larg_txt, &tf_tit, p.text);
        if n1 < tit.len() {
            linha(dc, &br, &tit[n1..], TXT, topo + 29.0, larg_txt, &tf_tit, p.text);
        }
        if !sub.is_empty() {
            linha(dc, &br, &w(&sub), TXT, topo + linhas * 16.0 + 11.0, larg_txt, &tf_sub, p.text2);
        }
        hits.push((Alvo::App, rf(M, M, mw - M, M + CAPA)));
        // a barra: a parte passada, 1 de folga, o pegador e o resto
        let (x0, x1) = (M, mw - M);
        let tem_fim = st.f.len > 1.0;
        let pos = posicao();
        let fr = if tem_fim { (pos / st.f.len).clamp(0.0, 1.0) as f32 } else { 0.0 };
        let xp = x0 + (x1 - x0) * fr;
        let pedaco = |a: f32, b: f32, c: Cor| {
            if b - a > 0.5 {
                br.SetColor(&c);
                dc.PushAxisAlignedClip(&rf(a, BARRA_Y - 2.0, b, BARRA_Y + 2.0), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                dc.FillRoundedRectangle(&rr(rf(x0, BARRA_Y - 1.5, x1, BARRA_Y + 1.5), 1.5, 1.5), &br);
                dc.PopAxisAlignedClip();
            }
        };
        if tem_fim {
            pedaco(x0, xp - 2.0, p.text);
            pedaco(xp + 2.0, x1, p.trilho);
            br.SetColor(&p.text);
            dc.FillRoundedRectangle(&rr(rf(xp - 1.0, BARRA_Y - 4.5, xp + 1.0, BARRA_Y + 4.5), 1.0, 1.0), &br);
            hits.push((Alvo::Barra, rf(x0 - 4.0, BARRA_Y - 8.0, x1 + 4.0, BARRA_Y + 7.0)));
        } else {
            // ao vivo ou sem duração: não há por onde arrastar
            pedaco(x0, x1, p.trilho);
        }
        let tf_t = ui::format(10.0, DWRITE_FONT_WEIGHT_MEDIUM, false, left);
        let tf_td = ui::format(10.0, DWRITE_FONT_WEIGHT_MEDIUM, false, DWRITE_TEXT_ALIGNMENT_TRAILING);
        // sem duração, o app não conta a posição e a da Ilha é só uma estimativa: melhor nenhum número que um errado
        linha(dc, &br, &w(&if tem_fim { tempo(pos) } else { "--:--".to_string() }), x0, TEMPO_BASE, 80.0, &tf_t, p.text);
        linha(dc, &br, &w(&if tem_fim { tempo(st.f.len) } else { "--:--".to_string() }), x1 - 80.0, TEMPO_BASE, 80.0, &tf_td, p.text2);
        // os botões, a 45 do meio; o que o app não aceita fica apagado
        let m = mw / 2.0;
        simbolo_em(&rt, &br, "backward.fill", m - 45.0, BOTOES_Y, 22.0, 12.4, if st.f.can_prev { p.botao } else { p.apagado });
        simbolo_em(&rt, &br, "forward.fill", m + 45.0, BOTOES_Y, 22.0, 12.4, if st.f.can_next { p.botao } else { p.apagado });
        if st.f.playing {
            simbolo_em(&rt, &br, "pause.fill", m, BOTOES_Y, 14.2, 19.2, p.botao);
        } else {
            simbolo_em(&rt, &br, "play.fill", m + 1.2, BOTOES_Y, 17.5, 19.5, p.botao); // o triângulo pende para a direita
        }
        if st.f.can_prev {
            hits.push((Alvo::Anterior, botao(m - 45.0, BOTOES_Y)));
        }
        hits.push((Alvo::Tocar, botao(m, BOTOES_Y)));
        if st.f.can_next {
            hits.push((Alvo::Proxima, botao(m + 45.0, BOTOES_Y)));
        }
        y0 = ALT;
    } else {
        // nada com mídia: o app Música, como no módulo da Central de Controle; o tocar abre ele
        capa(dc, &br, M, M, CAPA, None, icone_musica(dc), &p);
        let cy = M + CAPA / 2.0;
        linha(dc, &br, &w(&tr("Música")), TXT, cy + 4.6, mw - 84.0 - TXT, &tf_tit, p.text);
        simbolo_em(&rt, &br, "play.fill", mw - 63.0, cy, 13.2, 13.2, p.botao);
        simbolo_em(&rt, &br, "forward.fill", mw - 26.0, cy, 17.0, 12.0, p.apagado);
        hits.push((Alvo::Tocar, botao(mw - 63.0, cy)));
        y0 = ALT_VAZIO;
    }
    // os outros apps com mídia: uma linha para cada um
    let px = 1.0 / sc();
    for (i, o) in st.outros.iter().enumerate() {
        br.SetColor(&p.sep);
        dc.FillRectangle(&rf(M, y0, mw - M, y0 + px), &br);
        let cy = y0 + ALT_OUTRO / 2.0;
        let b = if o.capa.is_empty() { None } else { ui::bitmap(&rt, o.aw, o.ah, &o.capa) };
        let icone = if b.is_none() { icone_do_app(&rt, &o.aumid) } else { None };
        capa(dc, &br, M, cy - CAPA_OUTRO / 2.0, CAPA_OUTRO, b.as_ref(), icone, &p);
        let (tx, lt) = (M + CAPA_OUTRO + 10.0, mw - 84.0 - (M + CAPA_OUTRO + 10.0));
        if o.artista.is_empty() {
            linha(dc, &br, &w(&o.titulo), tx, cy + 4.6, lt, &tf_tit, p.text);
        } else {
            linha(dc, &br, &w(&o.titulo), tx, cy - 2.0, lt, &tf_tit, p.text);
            linha(dc, &br, &w(&o.artista), tx, cy + 12.0, lt, &tf_sub, p.text2);
        }
        simbolo_em(&rt, &br, if o.tocando { "pause.fill" } else { "play.fill" }, mw - 63.0, cy, 13.2, 13.2, p.botao);
        simbolo_em(&rt, &br, "forward.fill", mw - 26.0, cy, 17.0, 12.0, if o.pode_proxima { p.botao } else { p.apagado });
        hits.push((Alvo::OutroApp(i), rf(M, y0 + 4.0, mw - 84.0, y0 + ALT_OUTRO - 4.0)));
        hits.push((Alvo::OutroTocar(i), botao(mw - 63.0, cy)));
        if o.pode_proxima {
            hits.push((Alvo::OutroProxima(i), botao(mw - 26.0, cy)));
        }
        y0 += ALT_OUTRO;
    }
    st.hits = hits;
    // a borda, igual à dos menus do Foco e do Som
    if liquid::on() {
        liquid::rim0(&rt, all, r, dark);
    } else {
        br.SetColor(&if dark { col(0.0, 0.0, 0.0, 0.45) } else { col(0.0, 0.0, 0.0, 0.12) });
        dc.DrawRoundedRectangle(&rr(rf(0.5, 0.5, mw - 0.5, h - 0.5), r, r), &br, 1.0, None);
        br.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.20) } else { col(1.0, 1.0, 1.0, 0.05) });
        dc.DrawRoundedRectangle(&rr(rf(1.5, 1.5, mw - 1.5, h - 1.5), r - 1.0, r - 1.0), &br, 1.0, None);
    }
    dc.PopLayer();
}
/// onde o painel fica: embaixo do item (em cima, com a barra na linha do Dock), sem sair do monitor
fn lugar() -> (i32, i32, i32, i32) {
    let item = s().item;
    let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    let mon = unsafe { MonitorFromPoint(POINT { x: item.left, y: item.bottom }, MONITOR_DEFAULTTONEAREST) };
    unsafe {
        let _ = GetMonitorInfoW(mon, &mut mi);
    }
    let k = ui::scale_mon(mon);
    let (w_, h) = ((LARG * k).round() as i32, (altura() * k).round() as i32);
    let x = item.left.min(mi.rcMonitor.right - w_ - (5.0 * k) as i32).max(mi.rcMonitor.left + (5.0 * k) as i32);
    let sequoia = comum::tema::sequoia() && !comum::tema::system1();
    let mut y = item.bottom + ((if liquid::on() { 3.0 } else if sequoia { 0.0 } else { 1.0 }) * k).round() as i32;
    if menubar::embaixo() {
        y = mi.rcMonitor.top.max(item.top - h - (6.0 * k).round() as i32);
    }
    (x, y, w_, h)
}
fn paint() {
    let st = s();
    if !st.open {
        return;
    }
    let k = sc();
    let (wpx, hpx) = ((LARG * k).round() as i32, (altura() * k).round() as i32);
    if ui::foto().is_none() {
        // a altura muda quando a mídia começa, acaba ou outro app entra
        let mut rc = RECT::default();
        unsafe {
            let _ = GetWindowRect(st.wnd, &mut rc);
            if rc.bottom - rc.top != hpx {
                let (x, y, w_, h) = lugar();
                let _ = SetWindowPos(st.back, None, x, y, w_, h, SWP_NOZORDER | SWP_NOACTIVATE);
                let _ = SetWindowPos(st.wnd, None, x, y, w_, h, SWP_NOZORDER | SWP_NOACTIVATE);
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

// ================= os outros apps com mídia
/// lê, numa thread, as sessões que não são a principal (com o painel aberto)
fn le_outros() {
    if shell::foto() || OUTROS_LENDO.swap(true, Ordering::SeqCst) {
        return;
    }
    let (aumid, titulo) = (s().f.aumid.clone(), s().f.title.clone());
    let com = s().f.has;
    std::thread::spawn(move || {
        let ci = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let lista = (|| -> Result<Vec<Outro>> {
            use GlobalSystemMediaTransportControlsSessionPlaybackStatus as PS;
            let mgr = ilha::espera(GlobalSystemMediaTransportControlsSessionManager::RequestAsync(), 3000)?;
            let mut v: Vec<Outro> = Vec::new();
            for x in mgr.GetSessions()? {
                let Ok(pi) = x.GetPlaybackInfo() else { continue };
                let status = pi.PlaybackStatus().unwrap_or_default();
                let Ok(p) = ilha::espera(x.TryGetMediaPropertiesAsync(), 1500) else { continue };
                let o = Outro {
                    aumid: x.SourceAppUserModelId().map(|a| a.to_string()).unwrap_or_default(),
                    titulo: p.Title().map(|a| a.to_string()).unwrap_or_default(),
                    artista: p.Artist().map(|a| a.to_string()).unwrap_or_default(),
                    tocando: status == PS::Playing,
                    pode_proxima: pi.Controls().and_then(|c| c.IsNextEnabled()).unwrap_or(false),
                    ..Default::default()
                };
                if !matches!(status, PS::Playing | PS::Paused) || o.titulo.trim().is_empty() || (com && o.aumid == aumid && o.titulo == titulo) {
                    continue;
                }
                let img = p.Thumbnail().ok().and_then(|t| ilha::espera(t.OpenReadAsync(), 1500).ok()).and_then(|t| central::decode_thumb(&t));
                let mut o = o;
                // a capa em tamanho cheio fica com a Ilha: se este app passar a ser o principal, ela aparece na hora
                let chave = ilha::chave_da_faixa(&o.titulo, &o.artista, &o.aumid);
                let img = match img {
                    Some((w, h, px)) => {
                        let mut i = ui::Img { w, h, px };
                        ui::downscale(&mut i, 600);
                        if !ilha::capa_de_outra_faixa(&chave, &i) {
                            ilha::guarda_capa(&chave, Some(i.clone()));
                        }
                        Some(i)
                    }
                    None => {
                        ilha::guarda_capa(&chave, None);
                        ilha::capa_guardada(&chave).flatten() // a que veio da internet
                    }
                };
                if let Some(mut i) = img {
                    ui::downscale(&mut i, 128);
                    (o.aw, o.ah, o.capa) = (i.w, i.h, i.px);
                }
                v.push(o);
                if v.len() == MAX_OUTROS {
                    break;
                }
            }
            Ok(v)
        })()
        .unwrap_or_default();
        *OUTROS.lock().unwrap() = lista;
        if ci.is_ok() {
            unsafe { CoUninitialize() };
        }
        OUTROS_LENDO.store(false, Ordering::SeqCst);
        avisa(WM_TB_OUTROS);
    });
}
/// tocar/pausar ou pular num dos outros apps
fn comanda_outro(o: &Outro, proxima: bool) {
    let (aumid, titulo) = (o.aumid.clone(), o.titulo.clone());
    std::thread::spawn(move || {
        let ci = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let _ = (|| -> Result<()> {
            let mgr = ilha::espera(GlobalSystemMediaTransportControlsSessionManager::RequestAsync(), 3000)?;
            for x in mgr.GetSessions()? {
                if x.SourceAppUserModelId()?.to_string() != aumid {
                    continue;
                }
                if ilha::espera(x.TryGetMediaPropertiesAsync(), 1500).and_then(|p| p.Title()).map(|t| t.to_string()).unwrap_or_default() != titulo {
                    continue;
                }
                ilha::espera(if proxima { x.TrySkipNextAsync() } else { x.TryTogglePlayPauseAsync() }, 1500)?;
                break;
            }
            Ok(())
        })();
        if ci.is_ok() {
            unsafe { CoUninitialize() };
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
        ilha::media_wake_lock(); // a Ilha escolhe de novo a sessão principal
        avisa(WM_TB_MIDIA);
    });
}

// ================= janela
fn avisa(m: u32) {
    let h = WND.load(Ordering::Relaxed);
    if h != 0 {
        unsafe {
            let _ = PostMessageW(HWND(h as *mut _), m, WPARAM(0), LPARAM(0));
        }
    }
}
fn fechar() {
    let st = s();
    if !st.open {
        return;
    }
    st.open = false;
    st.closed_at = unsafe { GetTickCount() };
    st.arrasta = None;
    ui::frame_clock(st.wnd, WM_TB_FRAME, false);
    unsafe {
        let _ = KillTimer(st.wnd, T_PASSO);
        let _ = ReleaseCapture();
        let _ = ShowWindow(st.wnd, SW_HIDE);
        let _ = ShowWindow(st.back, SW_HIDE);
    }
    ui::gpu_limpa(&mut st.s);
    st.bmp = None;
    backdrop::fade(st.back, 0.0, 1.0, 0.0, 0.0);
    menubar::sound_changed(false); // redesenha a barra: o destaque do item sai
}
/// a barra anda sozinha só enquanto toca (4 vezes por segundo: menos de 1 pt por passo)
fn relogio() {
    let st = s();
    unsafe {
        if st.open && st.f.has && st.f.playing {
            SetTimer(st.wnd, T_PASSO, 250, None);
        } else {
            let _ = KillTimer(st.wnd, T_PASSO);
        }
    }
}
fn alvo_em(x: f32, y: f32) -> Option<Alvo> {
    s().hits.iter().rev().find(|(_, r)| in_rect(r, x, y)).map(|h| h.0)
}
fn fracao(x: f32) -> f32 {
    ((x - M) / (LARG - 2.0 * M)).clamp(0.0, 1.0)
}
fn escolhe(a: Alvo) {
    let st = s();
    match a {
        Alvo::App => {
            let aumid = st.f.aumid.clone();
            fechar();
            ilha::activate(&aumid);
        }
        Alvo::Tocar if !st.f.has => {
            fechar();
            abrir_musica();
        }
        Alvo::Tocar => {
            // o botão muda na hora; a leitura seguinte confirma
            (st.f.pos, st.f.at) = (posicao(), anim::now());
            st.f.playing = !st.f.playing;
            ilha::media_cmd(1, 0.0);
            relogio();
        }
        Alvo::Proxima => ilha::media_cmd(12, 0.0),
        Alvo::Anterior => ilha::media_cmd(13, 0.0),
        Alvo::OutroApp(i) => {
            let aumid = st.outros.get(i).map(|o| o.aumid.clone()).unwrap_or_default();
            fechar();
            ilha::activate(&aumid);
        }
        Alvo::OutroTocar(i) | Alvo::OutroProxima(i) => {
            if let Some(o) = st.outros.get_mut(i) {
                comanda_outro(o, a == Alvo::OutroProxima(i));
                if a == Alvo::OutroTocar(i) {
                    o.tocando = !o.tocando;
                }
            }
        }
        Alvo::Barra => {}
    }
    paint();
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
        WM_TB_FRAME => {
            ui::frame_ack(h, WM_TB_FRAME);
            paint();
            if anim::painel_barra(anim::now() - st.open_at).done {
                ui::frame_clock(h, WM_TB_FRAME, false);
            }
            LRESULT(0)
        }
        WM_TB_MIDIA => {
            let tinha = st.f.has;
            ilha::faixa(&mut st.f);
            if tinha != st.f.has {
                menubar::sound_changed(false); // o item aparece ou some na barra
            }
            if st.open {
                relogio();
                le_outros();
                paint();
            }
            LRESULT(0)
        }
        WM_TB_OUTROS => {
            let novos = OUTROS.lock().unwrap().clone();
            if st.open && novos != st.outros {
                st.outros = novos;
                paint();
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            if alvo_em(px, py) == Some(Alvo::Barra) {
                st.arrasta = Some(fracao(px));
                SetCapture(h);
                paint();
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            if st.arrasta.is_some() {
                st.arrasta = Some(fracao(px));
                paint();
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            if let Some(f) = st.arrasta.take() {
                let _ = ReleaseCapture();
                let alvo = f as f64 * st.f.len;
                st.pulo = Some((alvo, anim::now()));
                ilha::media_cmd(5, alvo);
                paint();
            } else if let Some(a) = alvo_em(px, py) {
                escolhe(a);
            }
            LRESULT(0)
        }
        WM_CAPTURECHANGED => {
            if st.arrasta.take().is_some() {
                paint();
            }
            LRESULT(0)
        }
        WM_TIMER => {
            if w_.0 == T_PASSO {
                relogio(); // parado, o passo só serviu para o ícone que estava sendo lido
                paint();
            } else {
                let _ = crate::win_painel::timer(h, w_.0);
            }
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
/// a janela do painel na frente e o vidro do Shell atrás (como o menu do Foco)
pub fn create(hi: HINSTANCE) -> bool {
    let st = s();
    unsafe {
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc_), hInstance: hi, lpszClassName: w!("ShellTocandoPainel"), hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), ..Default::default() });
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(back_proc), hInstance: hi, lpszClassName: w!("ShellTocandoFundo"), ..Default::default() });
        st.wnd = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP, w!("ShellTocandoPainel"), w!("Tocando Agora"), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).unwrap_or_default();
        st.back = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_NOREDIRECTIONBITMAP, w!("ShellTocandoFundo"), w!(""), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).unwrap_or_default();
        if st.wnd.0.is_null() || st.back.0.is_null() {
            return false;
        }
        st.glass = backdrop::attach(st.back);
        let mut corner: u32 = 1;
        if !st.glass {
            let _ = DestroyWindow(st.back);
            st.back = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT, w!("ShellTocandoFundo"), w!(""), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).unwrap_or_default();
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
    WND.store(st.wnd.0 as isize, Ordering::Relaxed);
    avisa(WM_TB_MIDIA);
    true
}
/// a mídia mudou (chamado pela thread da mídia da Ilha)
pub fn mudou() {
    avisa(WM_TB_MIDIA);
}
/// o item aparece na barra agora? Sempre, só com mídia ("ativo") ou nunca, como no Mac
pub fn na_barra() -> bool {
    let v = shell::setting(AJUSTE, PADRAO);
    if v == "0" {
        return false;
    }
    if shell::foto() {
        return std::env::args().any(|a| a.starts_with("--painel=tocando"));
    }
    ilha::media_start(); // a mesma thread da Ilha, mesmo com ela desligada
    v == "1" || s().f.has
}
/// modo foto: --painel=tocando[:vazio][:tocando][:larga|semcapa][:título;artista;álbum;posição;duração]
pub fn foto(tela_w: f32, extra: &str) {
    let st = s();
    let partes: Vec<&str> = extra.split(':').collect();
    let dados: Vec<&str> = partes.iter().find(|p| p.contains(';')).map(|p| p.split(';').collect()).unwrap_or_default();
    let campo = |i: usize, d: &str| dados.get(i).map(|t| t.to_string()).unwrap_or_else(|| d.to_string());
    let (aw, ah) = if partes.contains(&"larga") { (160u32, 90u32) } else { (96, 96) };
    st.f = ilha::Faixa {
        has: !partes.contains(&"vazio"),
        playing: partes.contains(&"tocando"),
        title: campo(0, &tr("Música de exemplo")),
        artist: campo(1, &tr("Artista")),
        album: campo(2, ""),
        pos: campo(3, "59").parse().unwrap_or(0.0),
        len: campo(4, "219").parse().unwrap_or(0.0),
        at: anim::now(),
        aumid: campo(5, ""),
        art: if partes.contains(&"semcapa") { Vec::new() } else { (0..aw * ah).flat_map(|p| [(200 - p / aw) as u8, (90 + p % aw) as u8, (120 + p / aw) as u8, 255]).collect() },
        aw,
        ah,
        art_gen: 1,
        can_prev: true,
        can_next: true,
        ..Default::default()
    };
    if partes.contains(&"outro") {
        st.outros = vec![Outro { titulo: tr("Música de exemplo"), artista: tr("Artista"), pode_proxima: true, ..Default::default() }];
    }
    st.open = true;
    st.open_at = anim::now() - 10_000.0;
    let k = ui::foto_scale();
    st.s.foto_pos = (((tela_w - 320.0) * k).round(), (menubar::bar_pt() * k).round());
    paint();
}
pub fn is_open() -> bool {
    s().open
}
/// clique no item (`item`: onde ele está na tela): abre ou fecha o painel
pub fn toggle(item: RECT) {
    let st = s();
    if st.open {
        fechar();
        return;
    }
    if unsafe { GetTickCount() }.wrapping_sub(st.closed_at) < 300 || st.wnd.0.is_null() {
        return; // o clique no item acabou de fechar o painel (perdeu o foco)
    }
    st.open = true;
    st.open_at = anim::now();
    st.item = item;
    st.arrasta = None;
    st.pulo = None;
    st.outros.clear();
    ilha::faixa(&mut st.f);
    ilha::media_wake_lock(); // relê a posição: alguns apps só contam de vez em quando
    let (x, y, w_, h) = lugar();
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
    ui::frame_clock(st.wnd, WM_TB_FRAME, true);
    relogio();
    menubar::sound_changed(false);
}

#[cfg(test)]
mod testes {
    use super::*;
    #[test]
    fn tempos_como_no_mac() {
        assert_eq!(tempo(59.9), "00:59");
        assert_eq!(tempo(828.0), "13:48");
        assert_eq!(tempo(3723.0), "1:02:03");
        assert_eq!(tempo(-4.0), "00:00");
    }
    #[test]
    fn capas_guardadas() {
        let img = |v: u8| ui::Img { w: 1, h: 1, px: vec![v; 4] };
        let (a, b) = (ilha::chave_da_faixa("A", "x", "app"), ilha::chave_da_faixa("B", "x", "app"));
        assert!(ilha::capa_guardada(&a).is_none());
        ilha::guarda_capa(&a, None);
        assert!(matches!(ilha::capa_guardada(&a), Some(None)));
        ilha::guarda_capa(&a, Some(img(1)));
        ilha::guarda_capa(&a, None); // não apaga a que já veio
        assert_eq!(ilha::capa_guardada(&a).flatten().map(|i| i.px), Some(vec![1; 4]));
        assert!(ilha::capa_de_outra_faixa(&b, &img(1)));
        assert!(!ilha::capa_de_outra_faixa(&b, &img(2)));
        assert!(!ilha::capa_de_outra_faixa(&ilha::chave_da_faixa("B", "x", "outro"), &img(1)));
    }
    #[test]
    fn artista_e_album() {
        assert_eq!(artista_album("A", "B"), "A – B");
        assert_eq!(artista_album("A", ""), "A");
        assert_eq!(artista_album("", "B"), "B");
    }
}
