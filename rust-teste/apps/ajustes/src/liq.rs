//! "Animações líquidas" nos controles do Ajustes (Tahoe e Golden Gate com a Composição): o botão do slider e do
//! interruptor como no rust-glass (widgets/slider.rs, widgets/toggle.rs e widgets/thumb.rs), com as mesmas molas e
//! tamanhos. O vidro dos botões entra numa fila e é desenhado pelo shader (comum::liquido_gpu) no fim do conteúdo,
//! lendo o que já foi desenhado (o trilho dobra dentro da lente).
use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use comum::liquido::{self, Cor4, Thumb, Tuning, Vidro, V2};
use comum::windows::Win32::Graphics::Direct2D::ID2D1DeviceContext;
use comum::RectF;

#[derive(Default)]
struct Ctl {
    thumb: Thumb,
    rel: liquido::Relogio,
    /// o valor da última vez (o interruptor: troca = o pulinho para dentro da lente)
    on: Option<bool>,
    /// slider: o desvio entre o ponteiro e o centro do botão ao pegar (Grab)
    grab: f32,
    segurado: bool,
    quadro: u64,
}
thread_local! {
    static CTL: RefCell<HashMap<String, Ctl>> = RefCell::new(HashMap::new());
    static FILA: RefCell<Vec<Vidro>> = const { RefCell::new(Vec::new()) };
    static DC: RefCell<Option<ID2D1DeviceContext>> = const { RefCell::new(None) };
    static MEXENDO: Cell<bool> = const { Cell::new(false) };
    static QUADRO: Cell<u64> = const { Cell::new(0) };
    /// o interruptor segurado (a chave da linha) e o x do ponteiro (DIPs)
    pub static SEGURADO: RefCell<Option<String>> = const { RefCell::new(None) };
    pub static PONTEIRO: Cell<f32> = const { Cell::new(-1.0) };
}

/// começa o conteúdo: `dc` = o contexto da cena (None = sem Composição: o desenho de sempre)
pub fn comecar(dc: Option<ID2D1DeviceContext>) {
    let ok = dc.is_some() && liquido::ligado() && !comum::liquido_gpu::falhou();
    DC.with(|d| *d.borrow_mut() = if ok { dc } else { None });
    if ok && liquido::luz_passo() {
        MEXENDO.with(|m| m.set(true)); // a luz ainda gira depois de rolar
    }
    QUADRO.with(|q| q.set(q.get() + 1));
}
/// as lentes da fila, por cima do conteúdo (chame antes de fechar o recorte do conteúdo)
pub fn terminar() {
    let dc = DC.with(|d| d.borrow_mut().take());
    FILA.with(|f| {
        let mut f = f.borrow_mut();
        if let Some(dc) = dc {
            for v in f.iter() {
                unsafe {
                    if !comum::liquido_gpu::desenhar(&dc, v, comum::liquido_gpu::Fundo::Alvo, 0) {
                        // o shader falhou neste quadro: o botão sólido de sempre, nunca sem botão
                        let r = v.formas[0].rect;
                        let rad = (r.bottom - r.top).min(r.right - r.left) / 2.0;
                        let c = v.material.tint.map(|t| t.alpha(1.0).d2d()).unwrap_or(comum::col(1.0, 1.0, 1.0, 1.0));
                        if let Ok(b) = dc.CreateSolidColorBrush(&c, None) {
                            dc.FillRoundedRectangle(&comum::rr(r, rad, rad), &b);
                        }
                    }
                }
            }
        }
        f.clear();
    });
    // os controles que sumiram da página não seguram memória
    let q = QUADRO.with(|q| q.get());
    CTL.with(|m| m.borrow_mut().retain(|_, c| q - c.quadro < 600));
}
/// o vidro do rust-glass está desenhando neste quadro
pub fn ativo() -> bool {
    DC.with(|d| d.borrow().is_some())
}
/// algum botão ainda se mexe (peça outro quadro); zera
pub fn mexendo() -> bool {
    MEXENDO.with(|m| m.replace(false))
}
fn com<R>(chave: &str, f: impl FnOnce(&mut Ctl) -> R) -> R {
    CTL.with(|m| {
        let mut m = m.borrow_mut();
        if !m.contains_key(chave) {
            m.insert(chave.to_string(), Ctl::default());
        }
        let c = m.get_mut(chave).unwrap();
        c.quadro = QUADRO.with(|q| q.get());
        f(c)
    })
}
fn ppp() -> f32 {
    DC.with(|d| {
        d.borrow().as_ref().map(|dc| unsafe {
            let (mut x, mut y) = (96.0f32, 96.0f32);
            dc.GetDpi(&mut x, &mut y);
            x / 96.0
        })
    })
    .unwrap_or(1.0)
}

/// O botão do slider (Slider do rust-glass). `trilho` = o trilho desenhado; `v` = 0..1; `held` = sendo arrastado;
/// `altura` = a altura do botão em repouso (24 no rust-glass). Devolve o x do centro do botão (para o preenchimento)
/// e enfileira a lente. None = não está ativo (desenhe o botão de sempre).
pub fn slider(chave: &str, trilho: RectF, v: f32, held: bool, altura: f32, knob: Cor4, escuro: bool) -> Option<f32> {
    if !ativo() {
        return None;
    }
    let k = altura / 24.0;
    let rest = V2 { x: 37.0 * k, y: 24.0 * k };
    let lifted = V2 { x: 50.4 * k, y: 34.6 * k };
    let ox = trilho.left;
    let w = trilho.right - trilho.left;
    let (x0, x1) = (rest.x * 0.5, w - rest.x * 0.5);
    let to_x = |v: f32| x0 + (x1 - x0) * v.clamp(0.0, 1.0);
    let cy = (trilho.top + trilho.bottom) * 0.5;
    let p = PONTEIRO.with(|p| p.get());
    let (pos, f) = com(chave, |c| {
        let dt = c.rel.dt();
        let mut over = 0.0;
        if held && p >= 0.0 {
            if !c.segurado {
                let at = c.thumb.pos.value + ox;
                c.grab = if (p - at).abs() < lifted.x * 0.6 { p - at } else { 0.0 };
            }
            let x = p - ox - c.grab;
            over = liquido::rubber_band(x - x.clamp(x0, x1), 10.0 * k);
        }
        c.segurado = held;
        let target = to_x(v) + over;
        let gap = (c.thumb.pos.value - target).abs() / lifted.x;
        let follow = if held { Tuning::new(0.085 + 0.16 * liquido::smoothstep(0.4, 1.6, gap), 0.92) } else { Tuning::new(0.30, 0.82) };
        let f = c.thumb.step(dt, target, follow, held, rest, lifted);
        if !f.movendo {
            c.rel.parar();
        }
        (c.thumb.pos.value, f)
    });
    if f.movendo {
        MEXENDO.with(|m| m.set(true));
    }
    let px = ox + pos;
    let thumb = liquido::thumb_rect(V2 { x: px, y: cy }, &f, ppp());
    let g = liquido::thumb_glass(thumb, &f, knob, k, escuro);
    FILA.with(|q| q.borrow_mut().push(g));
    Some(px)
}

/// O botão do interruptor (Toggle do rust-glass) no trilho `trilho`. Devolve a posição 0..1 do botão (para a cor do
/// trilho) e enfileira o vidro. None = não está ativo.
pub fn interruptor(chave: &str, trilho: RectF, on: bool, enabled: bool, knob: Cor4, escuro: bool) -> Option<f32> {
    if !ativo() {
        return None;
    }
    let held = enabled && SEGURADO.with(|s| s.borrow().as_deref() == Some(chave));
    let k = (trilho.bottom - trilho.top) / 27.0;
    let rest = V2 { x: 36.0 * k, y: 23.0 * k };
    let lifted = V2 { x: 52.0 * k, y: 35.0 * k };
    let pad = 2.0 * k;
    let ox = trilho.left;
    let x0 = pad + rest.x * 0.5;
    let x1 = (trilho.right - trilho.left) - pad - rest.x * 0.5;
    let cy = (trilho.top + trilho.bottom) * 0.5;
    let (pos, f) = com(chave, |c| {
        let dt = c.rel.dt();
        let home = if on { x1 } else { x0 };
        let primeira = c.on.is_none();
        let mudou = c.on.is_some_and(|o| o != on);
        c.on = Some(on);
        if primeira {
            c.thumb.pos.set(home);
        }
        if mudou && c.thumb.lift.value < 0.3 {
            c.thumb.lift.value = 0.31; // um toque: pula para dentro da lente na viagem
        }
        let follow = Tuning::new(0.32, 0.80);
        let f = c.thumb.step(dt, home, follow, held, rest, lifted);
        if !f.movendo {
            c.rel.parar();
        }
        (c.thumb.pos.value, f)
    });
    if f.movendo {
        MEXENDO.with(|m| m.set(true));
    }
    let t = ((pos - x0) / (x1 - x0)).clamp(0.0, 1.0);
    let thumb = liquido::thumb_rect(V2 { x: ox + pos, y: cy }, &f, ppp());
    let g = liquido::thumb_glass(thumb, &f, knob, k, escuro);
    FILA.with(|q| q.borrow_mut().push(g));
    Some(t)
}
