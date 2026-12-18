// siri_orbe.rs (entra no siri.rs por include!): a chegada da Siri nova do macOS 27 (Golden Gate).
//
// Medido no vídeo do MacVince "macOS 27 Released!" (5:49–5:57, a 10 quadros/s). Medidas e fontes em
// Documents\macOS27-Theme-Reference\SIRI-ANIMACAO.md.
// - Chamada, a Siri é um orbe de metal líquido no alto da tela: cromado e escuro, com borda clara, reflexo embaixo e
//   uma faixa de luz iridescente no meio que ondula enquanto escuta (~0,8 s no vídeo).
// - Pensando, o orbe encolhe e escurece até uma pérola preta com cinco pontinhos brancos girando em roda (~0,6 s).
// - Com a resposta, a pérola cresce para baixo com mola até o painel escuro e alto (~0,3 s): preto em cima, marrom
//   quente embaixo, com uma luz quente na borda de baixo. O texto entra logo depois, saindo do borrado.
// - Ao fechar, o painel desce um pouco e some.
//
// Aqui o orbe, a pérola e o crescimento vivem numa janela própria (sem vidro: são opacos). O painel da Siri
// (siri.rs) fica escondido até a pérola chegar ao tamanho dele e então aparece já no lugar. Com o Reduzir movimento,
// ou fora do Golden Gate, nada disto roda e o painel abre como antes.

use comum::liquido::{Spring, Tuning};
use comum::windows::Win32::Media::Audio::Endpoints::IAudioMeterInformation;
use comum::windows::Win32::Media::Audio::{eCapture, eConsole, IMMDeviceEnumerator, MMDeviceEnumerator};
use comum::windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};

const WM_SIRI_ORBE: u32 = WM_APP + 74;
/// o orbe de metal (no vídeo ~60 pt, estimado pela barra de 520 do Spotlight no mesmo quadro)
const ORBE_D: f32 = 60.0;
/// a pérola escura com os pontinhos
const PEROLA_D: f32 = 34.0;
/// o centro do orbe, abaixo do topo do painel
const ORBE_Y: f32 = 34.0;
/// canto do painel escuro da Siri nova
const R_GG: f32 = 26.0;
/// quanto o orbe fica sozinho antes de virar pérola (perguntando) ou de abrir o campo (ícone, atalho)
const ORBE_MS: f64 = 650.0;
/// o tempo mínimo da pérola, para os pontinhos aparecerem mesmo com resposta rápida
const PEROLA_MS: f64 = 450.0;

#[derive(Clone, Copy, PartialEq, Default, Debug)]
enum FaseOrbe {
    #[default]
    Nada,
    Orbe,
    Perola,
    Abre,
    Some,
}

#[derive(Default)]
struct Orbe {
    wnd: HWND,
    s: ui::GpuSurface,
    fase: FaseOrbe,
    fase_at: f64,
    ultimo: f64,
    /// diâmetro (DIP)
    tam: Spring,
    /// 0 metal, 1 pérola preta
    escuro: Spring,
    /// 0 pérola, 1 painel
    abre: Spring,
    /// opacidade
    vis: Spring,
    /// o painel, em DIP dentro desta janela (que fica no mesmo lugar da janela do painel)
    alvo: RectF,
    wpx: i32,
    hpx: i32,
    k: f32,
    teste: bool,
    mic: Option<IAudioMeterInformation>,
    mic_at: f64,
    pico: f32,
}
static OS: Global<Option<Orbe>> = Global::new(None);
fn o() -> &'static mut Orbe {
    OS.get().get_or_insert_with(|| Orbe { k: 1.0, mic_at: -1.0e9, ..Default::default() })
}
/// a Siri nova do macOS 27: no Golden Gate, com movimento
fn gg_nova() -> bool {
    liquid::golden()
}
fn orbe_quer() -> bool {
    gg_nova() && !anim::reduce_motion() && !ui::em_foto()
}
/// o nível do microfone agora (0..1), o mesmo medidor da Ilha (IAudioMeterInformation do microfone padrão)
fn mic_pico() -> f32 {
    let a = o();
    let now = anim::now();
    if a.mic.is_none() && now - a.mic_at > 3000.0 {
        a.mic_at = now;
        unsafe {
            if let Ok(en) = CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL) {
                if let Ok(dev) = en.GetDefaultAudioEndpoint(eCapture, eConsole) {
                    a.mic = dev.Activate::<IAudioMeterInformation>(CLSCTX_ALL, None).ok();
                }
            }
        }
    }
    let p = match &a.mic {
        Some(m) => unsafe { m.GetPeakValue() }.unwrap_or(0.0),
        None => 0.0,
    };
    // sobe rápido e desce devagar, como um VU
    let alvo = (p.sqrt() * 1.6).clamp(0.0, 1.0);
    a.pico = if alvo > a.pico { alvo } else { a.pico + (alvo - a.pico) * 0.18 };
    a.pico
}
/// a força da luz quente embaixo do painel: acesa, mais forte escutando, pulsando com a voz
fn luz_gg(now: f64) -> f32 {
    let st = s();
    if st.entrada && voz::ouvindo() {
        0.55 + 0.45 * mic_pico()
    } else if st.busy {
        0.55 + 0.15 * (now / 420.0).sin() as f32
    } else {
        0.5
    }
}
/// o corpo do painel da Siri nova: o degradê escuro (preto em cima, marrom quente embaixo) e a luz quente na borda de baixo
unsafe fn corpo_gg(dc: &ID2D1DeviceContext, bx: RectF, rad: f32, luz: f32) {
    let rt: ID2D1RenderTarget = dc.cast().unwrap();
    let stops = [(0.0, col(0.025, 0.025, 0.03, 0.97)), (0.55, col(0.08, 0.066, 0.06, 0.95)), (1.0, col(0.22, 0.15, 0.11, 0.93))];
    if let Some(lg) = linear(&rt, &stops, pt(bx.left, bx.top), pt(bx.left, bx.bottom)) {
        dc.FillRoundedRectangle(&rr(bx, rad, rad), &lg);
    }
    if luz > 0.01 {
        let (w_, h_) = (bx.right - bx.left, bx.bottom - bx.top);
        let ry = (h_ * 0.5).min(30.0);
        let c_ = pt((bx.left + bx.right) / 2.0, bx.bottom - 1.0);
        let stops = [(0.0, col(1.0, 0.94, 0.82, 0.90 * luz)), (0.3, col(1.0, 0.74, 0.48, 0.50 * luz)), (1.0, col(1.0, 0.60, 0.35, 0.0))];
        if let Some(rg) = radial(&rt, &stops, c_, pt(0.0, 0.0), w_ * 0.42, ry) {
            dc.PushAxisAlignedClip(&bx, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            dc.FillEllipse(&ell(c_, w_ * 0.42, ry), &rg);
            dc.PopAxisAlignedClip();
        }
    }
}
/// o orbe de metal líquido da Siri nova. `escuro` 0..1 leva à pérola preta; `pontos` 0..1 mostra os cinco pontinhos
/// em roda; `voz` 0..1 engrossa e agita a faixa de luz
unsafe fn orbe_metal(dc: &ID2D1DeviceContext, c_: Ponto, r: f32, t: f64, escuro: f32, pontos: f32, voz_: f32, alfa: f32) {
    if r < 0.5 || alfa < 0.005 {
        return;
    }
    let rt: ID2D1RenderTarget = dc.cast().unwrap();
    let Ok(br) = dc.CreateSolidColorBrush(&col(0.0, 0.0, 0.0, 0.16 * alfa), None) else { return };
    // a sombra no chão
    dc.FillEllipse(&ell(pt(c_.x, c_.y + r * 0.92), r * 0.72, r * 0.2), &br);
    // o metal: escuro por dentro, com a borda clara
    let base = [(0.0, col(0.32, 0.32, 0.35, alfa)), (0.55, col(0.11, 0.11, 0.13, alfa)), (0.86, col(0.36, 0.37, 0.41, alfa)), (1.0, col(0.84, 0.86, 0.90, alfa))];
    if let Some(rg) = radial(&rt, &base, pt(c_.x, c_.y - r * 0.12), pt(0.0, 0.0), r * 1.04, r * 1.04) {
        dc.FillEllipse(&ell(c_, r, r), &rg);
    }
    let m = 1.0 - escuro;
    if m > 0.01 {
        // o reflexo claro embaixo (o chão refletido)
        let refl = [(0.0, col(1.0, 1.0, 1.0, 0.42 * m * alfa)), (1.0, col(1.0, 1.0, 1.0, 0.0))];
        if let Some(rg) = radial(&rt, &refl, pt(c_.x, c_.y + r * 0.5), pt(0.0, 0.0), r * 0.62, r * 0.34) {
            dc.FillEllipse(&ell(pt(c_.x, c_.y + r * 0.5), r * 0.62, r * 0.34), &rg);
        }
        // a faixa de luz iridescente no meio, que ondula (e engrossa com a voz)
        let mut b0 = mat::ident();
        dc.GetTransform(&mut b0);
        let incl = 9.0 * (t / 700.0).sin() as f32 * (1.0 + voz_);
        dc.SetTransform(&mat::mul(&mat::rot(incl, c_.x, c_.y), &b0));
        let cy = c_.y + r * (0.06 + 0.07 * (t / 380.0).sin() as f32);
        let ry = r * (0.13 + 0.03 * (t / 260.0).sin() as f32) * (1.0 + 0.8 * voz_);
        let halo = [(0.0, col(1.0, 1.0, 1.0, 0.34 * m * alfa)), (1.0, col(1.0, 1.0, 1.0, 0.0))];
        if let Some(rg) = radial(&rt, &halo, pt(c_.x, cy), pt(0.0, 0.0), r * 0.86, ry * 2.2) {
            dc.FillEllipse(&ell(pt(c_.x, cy), r * 0.86, ry * 2.2), &rg);
        }
        let a_ = m * alfa;
        let faixa = [
            (0.0, col(0.40, 0.70, 1.0, 0.0)),
            (0.18, col(0.40, 0.72, 1.0, 0.75 * a_)),
            (0.42, col(1.0, 1.0, 1.0, a_)),
            (0.62, col(1.0, 0.58, 0.82, 0.85 * a_)),
            (0.82, col(1.0, 0.70, 0.32, 0.7 * a_)),
            (1.0, col(1.0, 0.70, 0.32, 0.0)),
        ];
        if let Some(lg) = linear(&rt, &faixa, pt(c_.x - r * 0.8, cy), pt(c_.x + r * 0.8, cy)) {
            dc.FillEllipse(&ell(pt(c_.x, cy), r * 0.78, ry), &lg);
        }
        dc.SetTransform(&b0);
        // o brilho do alto
        let topo = [(0.0, col(1.0, 1.0, 1.0, 0.55 * a_)), (1.0, col(1.0, 1.0, 1.0, 0.0))];
        if let Some(rg) = radial(&rt, &topo, pt(c_.x - r * 0.12, c_.y - r * 0.64), pt(0.0, 0.0), r * 0.46, r * 0.2) {
            dc.FillEllipse(&ell(pt(c_.x - r * 0.12, c_.y - r * 0.64), r * 0.46, r * 0.2), &rg);
        }
    }
    if escuro > 0.01 {
        // a pérola: o metal apaga no preto, só o aro continua
        br.SetColor(&col(0.02, 0.02, 0.025, 0.93 * escuro * alfa));
        dc.FillEllipse(&ell(c_, r - 0.8, r - 0.8), &br);
    }
    br.SetColor(&col(1.0, 1.0, 1.0, 0.3 * alfa));
    dc.DrawEllipse(&ell(c_, r - 0.5, r - 0.5), &br, 1.0, None);
    if pontos > 0.01 {
        // os cinco pontinhos girando em roda, o da frente mais aceso
        let giro = (t / 1000.0) as f32 * std::f32::consts::TAU * 0.85;
        for i in 0..5 {
            let a = giro + i as f32 * std::f32::consts::TAU / 5.0;
            let rd = r * 0.4;
            let p = pt(c_.x + a.cos() * rd, c_.y + a.sin() * rd);
            br.SetColor(&col(1.0, 1.0, 1.0, (0.35 + 0.65 * i as f32 / 4.0) * pontos * alfa));
            dc.FillEllipse(&ell(p, r * 0.085, r * 0.085), &br);
        }
    }
}
/// começa a chegada com o orbe (o painel já tem lugar e conteúdo, mas fica escondido). `false`: não é o caso, abre
/// o painel como antes
fn orbe_comeca(x: i32, y: i32, k: f32, teste: bool) -> bool {
    if !orbe_quer() {
        return false;
    }
    let a = o();
    if a.fase == FaseOrbe::Orbe || a.fase == FaseOrbe::Perola {
        return true; // já chegando: segue
    }
    unsafe {
        if a.wnd.0.is_null() || !IsWindow(a.wnd).as_bool() {
            let hi = shell::inst();
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(orbe_proc), hInstance: hi, lpszClassName: w!("ShellSiriOrbe"), hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), ..Default::default() });
            a.wnd = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP, w!("ShellSiriOrbe"), w!("Siri"), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).unwrap_or_default();
            if a.wnd.0.is_null() {
                return false;
            }
            apps::ours().push(a.wnd);
            a.s = ui::GpuSurface::default();
            a.s.hwnd = a.wnd;
        }
    }
    let st = s();
    a.k = k;
    a.teste = teste;
    a.wpx = ((st.w + 2.0 * M) * k).round() as i32;
    a.hpx = ((ORBE_Y + ORBE_D + 2.0 * M + 24.0) * k).round() as i32;
    a.fase = FaseOrbe::Orbe;
    let now = anim::now();
    a.fase_at = now;
    a.ultimo = now;
    a.tam = Spring::new(ORBE_D * 0.2);
    a.escuro = Spring::new(0.0);
    a.abre = Spring::new(0.0);
    a.vis = Spring::new(0.0);
    a.pico = 0.0;
    unsafe {
        let _ = SetWindowPos(a.wnd, HWND_TOPMOST, x, y, a.wpx, a.hpx, SWP_NOACTIVATE);
    }
    orbe_pinta(now);
    unsafe {
        let _ = ShowWindow(a.wnd, if teste { SW_SHOWNOACTIVATE } else { SW_SHOW });
        if !teste {
            shell::libera_frente();
            let _ = SetForegroundWindow(a.wnd); // o Esc fecha enquanto ela chega
        }
    }
    ui::frame_clock(a.wnd, WM_SIRI_ORBE, true);
    true
}
/// a pérola acabou de crescer até o painel: ele aparece já no lugar e no tamanho, e esta janela some
fn orbe_entrega() {
    let a = o();
    let st = s();
    a.fase = FaseOrbe::Nada; // antes de passar a frente: o WM_ACTIVATE desta janela não fecha a Siri
    let (cx, cy) = (st.wpx as f32 / 2.0, st.hpx as f32 / 2.0);
    if st.glass {
        backdrop::fade(st.back, 1.0, 1.0, cx, cy);
    }
    ui::gpu_motion(&st.s, 1.0, cx, cy, 1.0);
    st.open_at = anim::now() - 5000.0; // a mola de abrir do painel já passou: foi a pérola
    if !st.busy && !st.a.is_empty() {
        st.answer_at = anim::now(); // a resposta entra agora, aparecendo e "digitada"
    }
    paint();
    unsafe {
        if !st.back.0.is_null() {
            let _ = ShowWindow(st.back, SW_SHOWNOACTIVATE);
        }
        let _ = ShowWindow(st.wnd, if a.teste { SW_SHOWNOACTIVATE } else { SW_SHOW });
        if a.teste {
            SetTimer(st.wnd, T_TESTE, 8000, None);
        } else {
            shell::libera_frente();
            let _ = SetForegroundWindow(st.wnd);
            let _ = SetFocus(st.wnd);
        }
        let _ = ShowWindow(a.wnd, SW_HIDE);
    }
    ui::frame_clock(a.wnd, WM_SIRI_ORBE, false);
    ui::frame_clock(st.wnd, WM_SIRI_FRAME, true);
}
/// a Siri fechou enquanto chegava: o orbe (ou a pérola) encolhe e some
fn orbe_fecha() {
    let a = o();
    if a.fase == FaseOrbe::Nada || a.fase == FaseOrbe::Some {
        return;
    }
    a.fase = FaseOrbe::Some;
    a.fase_at = anim::now();
    ui::frame_clock(a.wnd, WM_SIRI_ORBE, true);
}
/// a pérola começa a crescer até o painel (que o paint() já pôs no tamanho certo, escondido)
fn orbe_abre(now: f64) {
    let a = o();
    let st = s();
    paint(); // mede o painel com o conteúdo de agora
    let mut wr = RECT::default();
    unsafe {
        let _ = GetWindowRect(st.wnd, &mut wr);
        a.wpx = wr.right - wr.left;
        a.hpx = (wr.bottom - wr.top).max(a.hpx);
        let _ = SetWindowPos(a.wnd, HWND_TOPMOST, wr.left, wr.top, a.wpx, a.hpx, SWP_NOACTIVATE);
    }
    a.alvo = rf(M, M, M + st.w, M + st.hh);
    a.fase = FaseOrbe::Abre;
    a.fase_at = now;
    a.abre = Spring::new(0.0);
}
fn orbe_passo(now: f64) -> bool {
    let a = o();
    let st = s();
    let dt = (((now - a.ultimo) / 1000.0) as f32).clamp(0.0, 0.05);
    a.ultimo = now;
    let desde = now - a.fase_at;
    match a.fase {
        FaseOrbe::Nada => return false,
        FaseOrbe::Orbe => {
            a.tam.step(ORBE_D, Tuning::BOUNCY, dt);
            a.vis.step(1.0, Tuning::SNAP, dt);
            if desde > ORBE_MS && !(st.entrada && voz::ouvindo()) {
                if st.busy {
                    a.fase = FaseOrbe::Perola;
                    a.fase_at = now;
                } else {
                    orbe_abre(now); // o campo de digitar (ícone, atalho) ou a resposta já pronta
                }
            }
        }
        FaseOrbe::Perola => {
            a.tam.step(PEROLA_D, Tuning::SMOOTH, dt);
            a.escuro.step(1.0, Tuning::new(0.3, 1.0), dt);
            a.vis.step(1.0, Tuning::SNAP, dt);
            if desde > PEROLA_MS && !st.busy {
                orbe_abre(now); // chegou a resposta
            }
        }
        FaseOrbe::Abre => {
            let m = a.abre.step(1.0, Tuning::new(0.34, 0.82), dt);
            a.escuro.step(1.0, Tuning::SNAP, dt);
            if !m || desde > 900.0 {
                orbe_entrega();
                return false;
            }
        }
        FaseOrbe::Some => {
            a.tam.step(a.tam.value.min(PEROLA_D) * 0.6, Tuning::SMOOTH, dt);
            let v = a.vis.step(0.0, Tuning::SNAP, dt);
            if !v || a.vis.value < 0.01 || desde > 600.0 {
                a.fase = FaseOrbe::Nada;
                unsafe {
                    let _ = ShowWindow(a.wnd, SW_HIDE);
                }
                return false;
            }
        }
    }
    true // os pontinhos, a faixa de luz e as molas: enquanto há fase, há quadro
}
fn orbe_pinta(now: f64) {
    let a = o();
    if a.wnd.0.is_null() {
        return;
    }
    let st = s();
    let Some(dc) = ui::gpu_begin(&mut a.s, a.wpx, a.hpx, a.k) else { return };
    let t = now - a.fase_at.min(now);
    let c_ = pt(a.wpx as f32 / a.k / 2.0, M + ORBE_Y);
    let ouvindo = st.entrada && voz::ouvindo();
    let voz_ = if ouvindo { mic_pico() } else { 0.0 };
    unsafe {
        if a.fase == FaseOrbe::Abre {
            // a pérola cresce para baixo até o painel: o corpo escuro com a luz quente embaixo, os pontinhos apagando
            let m = a.abre.value.max(0.0);
            let d = PEROLA_D;
            let de = rf(c_.x - d / 2.0, c_.y - d / 2.0, c_.x + d / 2.0, c_.y + d / 2.0);
            let bx = rf(
                de.left + (a.alvo.left - de.left) * m,
                de.top + (a.alvo.top - de.top) * m,
                de.right + (a.alvo.right - de.right) * m,
                de.bottom + (a.alvo.bottom - de.bottom) * m,
            );
            let lado = (bx.right - bx.left).min(bx.bottom - bx.top).max(1.0);
            let rad = (d / 2.0 + (R_GG - d / 2.0) * m.min(1.0)).min(lado / 2.0);
            corpo_gg(&dc, bx, rad, luz_gg(now) * m.min(1.0));
            if let Ok(br) = dc.CreateSolidColorBrush(&col(1.0, 1.0, 1.0, 0.14), None) {
                dc.DrawRoundedRectangle(&rr(rf(bx.left + 0.5, bx.top + 0.5, bx.right - 0.5, bx.bottom - 0.5), rad, rad), &br, 1.0, None);
            }
            let p = (1.0 - m * 2.5).clamp(0.0, 1.0);
            if p > 0.0 {
                if let Ok(br) = dc.CreateSolidColorBrush(&col(1.0, 1.0, 1.0, 1.0), None) {
                    let giro = (now / 1000.0) as f32 * std::f32::consts::TAU * 0.85;
                    for i in 0..5 {
                        let an = giro + i as f32 * std::f32::consts::TAU / 5.0;
                        let q = pt(c_.x + an.cos() * d * 0.2, c_.y + an.sin() * d * 0.2);
                        br.SetColor(&col(1.0, 1.0, 1.0, (0.35 + 0.65 * i as f32 / 4.0) * p));
                        dc.FillEllipse(&ell(q, d * 0.042, d * 0.042), &br);
                    }
                }
            }
        } else {
            let pontos = if a.fase == FaseOrbe::Perola || (a.fase == FaseOrbe::Some && a.escuro.value > 0.5) { a.escuro.value } else { 0.0 };
            orbe_metal(&dc, c_, a.tam.value.max(0.0) / 2.0, t, a.escuro.value.clamp(0.0, 1.0), pontos, voz_, a.vis.value.clamp(0.0, 1.0));
        }
    }
    ui::gpu_end(&mut a.s);
}
unsafe extern "system" fn orbe_proc(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    match m {
        WM_SIRI_ORBE => {
            ui::frame_ack(h, WM_SIRI_ORBE);
            let now = anim::now();
            let mexe = orbe_passo(now);
            if o().fase != FaseOrbe::Nada {
                orbe_pinta(now);
            }
            if !mexe && o().fase == FaseOrbe::Nada {
                ui::frame_clock(h, WM_SIRI_ORBE, false);
            }
            LRESULT(0)
        }
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_KEYDOWN => {
            if VIRTUAL_KEY(w_.0 as u16) == VK_ESCAPE {
                fecha();
            }
            LRESULT(0)
        }
        WM_ACTIVATE => {
            let a = o();
            if loword(w_.0) == WA_INACTIVE && !a.teste && matches!(a.fase, FaseOrbe::Orbe | FaseOrbe::Perola) {
                log!("siri: o orbe perdeu a frente; fecha");
                fecha();
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(h, m, w_, l),
    }
}
