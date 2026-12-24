//! Medições de desempenho (diag_desempenho=1 no ajustes.txt, lido ao abrir o Shell; desligado por padrão).
//! A cada 10 s o shell.log ganha uma linha "desempenho:" com:
//! - CPU do Shell nos últimos 10 s (% de um núcleo) e se algo animou nesse tempo (parado = nenhum relógio de quadros);
//! - os WM_TIMER que a thread da interface tratou, por janela e id (quem acorda o Shell parado);
//! - cada relógio de quadros (ui::frame_clock) que rodou: quadros, quadros perdidos (o anterior ainda não tratado),
//!   trancos (intervalo entre dois quadros tratados > 1,5 atualização da tela), pior intervalo, pior atraso entre o
//!   aviso do quadro e o tratamento, e o tempo do pedido até o 1º quadro;
//! - painéis abertos (desempenho::Abrir): quanto a abertura levou na thread da interface.
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Dwm::*;
use comum::windows::Win32::System::Threading::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;

use crate::{anim, log, shell};

static LIGADO: AtomicBool = AtomicBool::new(false);
pub fn ligado() -> bool {
    LIGADO.load(Ordering::Relaxed)
}

#[derive(Default, Clone)]
struct Relogio {
    quadros: u32,
    perdidos: u32,
    trancos: u32,
    pior_intervalo: f64,
    pior_atraso: f64,
    soma_atraso: f64,
    primeiro: Vec<f64>,
}
#[derive(Default)]
struct Est {
    relogios: BTreeMap<String, Relogio>,
    timers: BTreeMap<String, u32>,
    aberturas: Vec<(String, f64)>,
    animou: bool,
}
static EST: Mutex<Option<Est>> = Mutex::new(None);

fn com<R>(f: impl FnOnce(&mut Est) -> R) -> Option<R> {
    let mut g = EST.lock().ok()?;
    Some(f(g.get_or_insert_with(Est::default)))
}

/// período da tela em ms (para contar trancos)
pub fn periodo_ms() -> f64 {
    static P: std::sync::OnceLock<f64> = std::sync::OnceLock::new();
    *P.get_or_init(|| unsafe {
        let mut ti = DWM_TIMING_INFO { cbSize: std::mem::size_of::<DWM_TIMING_INFO>() as u32, ..Default::default() };
        if DwmGetCompositionTimingInfo(HWND::default(), &mut ti).is_ok() && ti.rateRefresh.uiNumerator != 0 {
            1000.0 * ti.rateRefresh.uiDenominator as f64 / ti.rateRefresh.uiNumerator as f64
        } else {
            1000.0 / 60.0
        }
    })
}

pub fn nome_janela(h: HWND) -> String {
    let mut b = [0u16; 64];
    let n = unsafe { GetClassNameW(h, &mut b) } as usize;
    String::from_utf16_lossy(&b[..n])
}

/// relógio de quadros: um quadro do vblank não foi mandado porque o anterior ainda não tinha sido tratado
pub fn perdido(nome: &str) {
    if ligado() {
        com(|e| e.relogios.entry(nome.to_string()).or_default().perdidos += 1);
    }
}
/// relógio de quadros: a interface começou a tratar um quadro. `intervalo` desde o quadro anterior tratado (0 = o
/// primeiro desta corrida), `atraso` entre o aviso e o tratamento, `desde_pedido` > 0 no 1º quadro da corrida
pub fn quadro(nome: &str, intervalo: f64, atraso: f64, desde_pedido: f64) {
    if !ligado() {
        return;
    }
    let per = periodo_ms();
    com(|e| {
        e.animou = true;
        let r = e.relogios.entry(nome.to_string()).or_default();
        r.quadros += 1;
        r.soma_atraso += atraso;
        r.pior_atraso = r.pior_atraso.max(atraso);
        if intervalo > 0.0 {
            r.pior_intervalo = r.pior_intervalo.max(intervalo);
            if intervalo > per * 1.5 {
                r.trancos += 1;
            }
        }
        if desde_pedido > 0.0 && r.primeiro.len() < 32 {
            r.primeiro.push(desde_pedido);
        }
    });
}

/// mede a abertura de um painel na thread da interface: `let _m = desempenho::Abrir::new("central");`
pub struct Abrir {
    nome: &'static str,
    t0: f64,
}
impl Abrir {
    pub fn new(nome: &'static str) -> Self {
        Abrir { nome, t0: if ligado() { anim::now() } else { 0.0 } }
    }
}
impl Drop for Abrir {
    fn drop(&mut self) {
        if self.t0 > 0.0 {
            let ms = anim::now() - self.t0;
            com(|e| e.aberturas.push((self.nome.to_string(), ms)));
        }
    }
}

thread_local!(static GANCHO: std::cell::Cell<isize> = const { std::cell::Cell::new(0) });
unsafe extern "system" fn ver_msg(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if code >= 0 && w.0 == PM_REMOVE.0 as usize && l.0 != 0 {
        let m = &*(l.0 as *const MSG);
        if m.message == WM_TIMER {
            let chave = if m.hwnd.0.is_null() { format!("proc@{:x}", m.lParam.0 as usize & 0xFFFFF) } else { format!("{}#{}", nome_janela(m.hwnd), m.wParam.0) };
            com(|e| *e.timers.entry(chave).or_default() += 1);
        }
    }
    CallNextHookEx(None, code, w, l)
}

fn cpu_ms() -> f64 {
    unsafe {
        let (mut a, mut b, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
        if GetProcessTimes(GetCurrentProcess(), &mut a, &mut b, &mut k, &mut u).is_err() {
            return 0.0;
        }
        let f = |t: FILETIME| ((t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64) as f64 / 10_000.0;
        f(k) + f(u)
    }
}

fn relatorio(cpu0: &mut f64, t0: &mut f64) {
    let (cpu, t) = (cpu_ms(), anim::now());
    let seconds = ((t - *t0) / 1000.0).max(0.001);
    let pct = if t > *t0 { (cpu - *cpu0) * 100.0 / (t - *t0) } else { 0.0 };
    *cpu0 = cpu;
    *t0 = t;
    let Some(e) = com(std::mem::take) else { return };
    let mut s = format!("desempenho: CPU {pct:.2}% de um núcleo{}", if e.animou { "" } else { " (parado)" });
    if !e.timers.is_empty() {
        let mut v: Vec<_> = e.timers.into_iter().collect();
        v.sort_by(|a, b| b.1.cmp(&a.1));
        let total: u32 = v.iter().map(|x| x.1).sum();
        s += &format!("; timers {:.1}/s:", total as f64 / seconds);
        for (k, n) in v.iter().take(8) {
            s += &format!(" {k}={n}");
        }
    }
    for (k, r) in e.relogios.iter() {
        let media = if r.quadros > 0 { r.soma_atraso / r.quadros as f64 } else { 0.0 };
        s += &format!("; quadros {k}: {} ({} perdidos, {} trancos, pior intervalo {:.1} ms, atraso médio {:.1} ms, pior {:.1} ms", r.quadros, r.perdidos, r.trancos, r.pior_intervalo, media, r.pior_atraso);
        if !r.primeiro.is_empty() {
            let m = r.primeiro.iter().sum::<f64>() / r.primeiro.len() as f64;
            s += &format!(", 1º quadro em {m:.1} ms");
        }
        s += ")";
    }
    for (k, ms) in e.aberturas.iter() {
        s += &format!("; abrir {k}: {ms:.1} ms");
    }
    log!("{s}");
}

/// na thread da interface, depois dos ajustes lidos
pub fn iniciar() {
    if shell::setting("diag_desempenho", "0") != "1" || shell::foto() {
        return;
    }
    LIGADO.store(true, Ordering::Relaxed);
    unsafe {
        if let Ok(h) = SetWindowsHookExW(WH_GETMESSAGE, Some(ver_msg), None, GetCurrentThreadId()) {
            GANCHO.with(|g| g.set(h.0 as isize));
        }
    }
    log!("desempenho: medindo (tela a {:.1} Hz); relatório a cada 10 s", 1000.0 / periodo_ms());
    std::thread::spawn(|| {
        let (mut cpu0, mut t0) = (cpu_ms(), anim::now());
        loop {
            std::thread::sleep(std::time::Duration::from_secs(10));
            relatorio(&mut cpu0, &mut t0);
        }
    });
}
