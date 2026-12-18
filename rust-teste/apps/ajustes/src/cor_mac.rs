//! O Painel de Cores do Mac (o do Shell, paineis.rs) para o Ajustes, no lugar do ChooseColor do Windows
//! ("chega de ver qualquer coisa do Windows", 18/12/2026). Assíncrono: o Ajustes manda "WacOSPainelDeCores" à
//! ShellMensagens com a janela que recebe a resposta e a cor de agora; o Shell responde "WacOSCorEscolhida"
//! (wParam 1 = OK, lParam = 0xRRGGBB) e o `f` guardado roda aqui, na thread da interface.
//! Sem o Shell rodando não há painel do Mac: aí (só aí) fica o ChooseColor do Windows.
use std::cell::RefCell;

use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::System::LibraryLoader::GetModuleHandleW;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

thread_local! {
    static PENDENTE: RefCell<Option<Box<dyn FnOnce(u32)>>> = RefCell::new(None);
    static RESPOSTA: RefCell<HWND> = RefCell::new(HWND::default());
}

unsafe extern "system" fn proc_(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if m == reg_msg("WacOSCorEscolhida") {
        let f = PENDENTE.with(|p| p.borrow_mut().take());
        if let (Some(f), true) = (f, w.0 == 1) {
            f((l.0 as u32) & 0xFF_FFFF);
            crate::rebuild();
        }
        return LRESULT(0);
    }
    DefWindowProcW(h, m, w, l)
}

/// a janela (escondida, dona = a do Ajustes, para o painel abrir em cima dela) que recebe a resposta
fn resposta() -> HWND {
    RESPOSTA.with(|r| {
        let mut r = r.borrow_mut();
        if !r.0.is_null() && unsafe { IsWindow(*r).as_bool() } {
            return *r;
        }
        unsafe {
            let hi: HINSTANCE = GetModuleHandleW(None).map(|m| m.into()).unwrap_or_default();
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc_), hInstance: hi, lpszClassName: w!("AjustesCorResposta"), ..Default::default() });
            *r = CreateWindowExW(WS_EX_TOOLWINDOW, w!("AjustesCorResposta"), w!(""), WS_POPUP, 0, 0, 0, 0, crate::window(), None, hi, None).unwrap_or_default();
        }
        *r
    })
}

/// pede a cor ao Painel de Cores do Shell; `f` recebe 0xRRGGBB quando o usuário clica OK (nada no Cancelar).
/// false: o Shell não está rodando (quem chama decide o que fazer)
pub fn escolher(inicial: u32, f: Box<dyn FnOnce(u32)>) -> bool {
    let Some(sh) = crate::paginas2::shell_msg_window() else { return false };
    let r = resposta();
    if r.0.is_null() {
        return false;
    }
    PENDENTE.with(|p| *p.borrow_mut() = Some(f));
    let ok = unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY); // o painel do Shell vem para a frente com o foco
        PostMessageW(sh, reg_msg("WacOSPainelDeCores"), WPARAM(r.0 as usize), LPARAM((inicial & 0xFF_FFFF) as isize)).is_ok()
    };
    if !ok {
        PENDENTE.with(|p| *p.borrow_mut() = None);
    }
    ok
}
