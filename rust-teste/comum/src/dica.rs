//! A dica (tooltip) dos controles dentro dos apps: o app diz o texto do controle sob o ponteiro e o Shell mostra a
//! dica dele (shell/src/dica.rs): com as "Animações líquidas", a dica do rust-glass em vidro de verdade (espera
//! 0,45 s, aparece em 0,16 s crescendo de 90 %). WM_COPYDATA 'DICA' para a janela ShellMensagens; texto vazio esconde.
use std::cell::RefCell;

use windows::Win32::Foundation::*;
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::UI::WindowsAndMessaging::*;

thread_local! {
    static ULTIMA: RefCell<String> = const { RefCell::new(String::new()) };
}
/// o controle sob o ponteiro mudou (`texto` vazio = nenhum): só manda quando muda
pub fn quer(dono: HWND, texto: &str) {
    let mudou = ULTIMA.with(|u| {
        let mut u = u.borrow_mut();
        if *u == texto {
            false
        } else {
            u.clear();
            u.push_str(texto);
            true
        }
    });
    if !mudou {
        return;
    }
    let Some(sh) = crate::util::find_window("ShellMensagens") else { return };
    let w: Vec<u16> = texto.encode_utf16().chain(std::iter::once(0)).collect();
    let cd = COPYDATASTRUCT { dwData: 0x4143_4944, cbData: (w.len() * 2) as u32, lpData: w.as_ptr() as *mut _ };
    unsafe {
        let mut r = 0usize;
        let _ = SendMessageTimeoutW(sh, WM_COPYDATA, WPARAM(dono.0 as usize), LPARAM(&cd as *const _ as isize), SMTO_ABORTIFHUNG, 100, Some(&mut r));
    }
}
