//! Recuperação do dispositivo da janela, inclusive no primeiro quadro da reserva.
//! Uma tentativa imediata e duas por temporizador, sem bloquear a fila de mensagens.
use super::*;
use comum::tahoe::Gfx;
use comum::windows::Win32::Graphics::Dxgi::{DXGI_ERROR_DEVICE_HUNG, DXGI_ERROR_DEVICE_REMOVED, DXGI_ERROR_DEVICE_RESET};

pub const T_GRAFICOS: usize = 15;
const ATRASOS: [u32; 2] = [200, 1000];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Estado {
    Normal,
    Pendente(usize),
    Recriando,
    Esperando(usize),
    Esgotado,
}

fn perda(hr: HRESULT) -> bool {
    matches!(hr, D2DERR_RECREATE_TARGET | DXGI_ERROR_DEVICE_REMOVED | DXGI_ERROR_DEVICE_RESET | DXGI_ERROR_DEVICE_HUNG)
}

pub fn redimensionar(w: u32, h: u32) {
    if w == 0 || h == 0 || s().graficos != Estado::Normal {
        return;
    }
    if let Some(g) = GFX.get().as_mut() {
        g.resize(w, h);
        // O resize já tenta outra swap chain. Se até ela falhou, o próximo
        // paint refaz o dispositivo inteiro com o tamanho atual da janela.
        if !g.valido() {
            s().graficos = Estado::Pendente(0);
        }
    }
}

// Sair deste escopo antes de soltar o alvo de composição do HWND.
fn quadro(g: &Gfx) -> Result<()> {
    let dc = g.begin(s().scale * 96.0).ok_or_else(|| Error::from(D2DERR_RECREATE_TARGET))?;
    let desenho = unsafe { render_gfx(&dc) };
    // Sempre encerrar o BeginDraw, mesmo quando o desenho saiu antes do Clear.
    let (fim, present) = g.end_com_status();
    resultado(desenho, fim, present)
}

fn resultado(desenho: Result<()>, fim: Result<()>, present: HRESULT) -> Result<()> {
    // Um erro secundário não deve mascarar a perda informada pelo outro estágio.
    if perda(present) {
        return Err(present.into());
    }
    fim.and(desenho).and(present.ok())
}

pub fn pintar() {
    pintar_com(quadro);
}

fn pintar_com(desenhar: impl Fn(&Gfx) -> Result<()>) {
    let tentativa = match s().graficos {
        Estado::Normal => {
            let Some(g) = GFX.get().as_ref() else { return };
            let Err(e) = desenhar(g) else { return };
            if g.minimizada() {
                return;
            }
            if !perda(e.code()) && g.valido() {
                // dev: as miniaturas voltam pela geração nova (cache de miniaturas)
                reset_thumbnails();
                s().pack_bmps.clear();
                return;
            }
            0
        }
        Estado::Pendente(n) if !unsafe { IsIconic(s().hwnd).as_bool() } => n,
        _ => return,
    };
    s().graficos = Estado::Recriando;
    reset_thumbnails();
    s().pack_bmps.clear();
    s().rt = None;
    pastacor::soltar_bitmaps();
    // Só pode haver um alvo superior por HWND. Soltar o antigo ANTES de init.
    *GFX.get() = None;
    if let Some(g) = Gfx::init(s().hwnd).filter(Gfx::valido) {
        media::trocar_dispositivo(&g);
        let g = GFX.get().insert(g);
        if desenhar(g).is_ok() && g.valido() {
            s().graficos = Estado::Normal;
            return;
        }
    }
    if let Some(&ms) = ATRASOS.get(tentativa) {
        s().graficos = Estado::Esperando(tentativa + 1);
        set_timer(T_GRAFICOS, ms);
    } else {
        s().graficos = Estado::Esgotado;
    }
}

pub fn temporizador() {
    kill_timer(T_GRAFICOS);
    if let Estado::Esperando(n) = s().graficos {
        s().graficos = Estado::Pendente(n);
        invalidate();
    }
}

// Sem repetição indefinida por WM_PAINT. Nova chance ao voltar à janela
// ou quando o Windows avisar de uma nova configuração de vídeo.
pub fn retomar() {
    if s().graficos == Estado::Esgotado {
        s().graficos = Estado::Pendente(0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn detecta_perda_mesmo_quando_so_present_falha() {
        assert!(resultado(Ok(()), Ok(()), HRESULT(0)).is_ok());
        assert!(resultado(Ok(()), Ok(()), HRESULT(0x087A0001)).is_ok()); // DXGI_STATUS_OCCLUDED
        assert!(perda(resultado(Ok(()), Ok(()), DXGI_ERROR_DEVICE_RESET).unwrap_err().code()));
        assert!(perda(resultado(Ok(()), Err(D2DERR_RECREATE_TARGET.into()), HRESULT(0)).unwrap_err().code()));
        assert!(!perda(E_INVALIDARG));
    }

    #[test]
    #[ignore = "requer área de trabalho do Windows e DirectComposition"]
    fn recupera_na_mesma_janela() {
        let _guard = estado::TEST_UI.lock().unwrap_or_else(|e| e.into_inner());
        assert!(app2d::init());
        let (fonts, ui, icons, body) = create_formats();
        estado::init(fonts, ui, icons, body);
        let h = unsafe {
            let hi: HINSTANCE = GetModuleHandleW(None).unwrap().into();
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                hInstance: hi,
                lpfnWndProc: Some(wnd_proc),
                lpszClassName: w!("FinderTesteRecuperacao"),
                ..Default::default()
            };
            assert_ne!(RegisterClassExW(&wc), 0);
            CreateWindowExW(WS_EX_NOREDIRECTIONBITMAP, wc.lpszClassName, w!(""), WS_OVERLAPPEDWINDOW, 0, 0, 960, 640, None, None, hi, None).unwrap()
        };
        s().hwnd = h;
        app2d::s().wnd = h;
        s().folder = "C:\\Projetos".into();
        s().tabs[0].folder = "C:\\Documentos".into();
        s().tabs.push(TabState { folder: "C:\\Projetos".into(), tag_view: -1, ..Default::default() });
        s().cur_tab = 1;
        s().back.push("C:\\".into());
        let g = Gfx::init(h).unwrap();
        let original = g.device().clone();
        let bmp = g.create_bitmap_bgra(1, 1, &[0; 4], 4).unwrap();
        s().images.insert("teste".into(), bmp, 4);
        s().pack_bmps.insert("teste".into(), None);
        *GFX.get() = Some(g);

        // Primeiro quadro da reserva: o dispositivo parecia válido antes do
        // Present. Injetar somente os HRESULT observados, sem afetar o driver.
        let chamadas = Cell::new(0);
        pintar_com(|g| {
            chamadas.set(chamadas.get() + 1);
            quadro(g)?;
            if chamadas.get() == 1 {
                return resultado(Ok(()), Err(D2DERR_RECREATE_TARGET.into()), DXGI_ERROR_DEVICE_REMOVED);
            }
            Ok(())
        });
        assert_eq!(chamadas.get(), 2);
        assert_eq!(s().graficos, Estado::Normal);
        assert_ne!(GFX.get().as_ref().unwrap().device(), &original);
        assert!(!s().images.contains_key("teste") && !s().pack_bmps.contains_key("teste"));
        assert_eq!(s().folder, "C:\\Projetos");
        assert_eq!(s().back, ["C:\\"]);
        assert_eq!(s().tabs.len(), 2);
        assert_eq!(s().tabs[0].folder, "C:\\Documentos");
        assert_eq!(s().cur_tab, 1);
        assert_eq!(s().hwnd, h);
        unsafe {
            SetWindowPos(h, None, 0, 0, 1040, 720, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE).unwrap();
        }
        assert_eq!(s().graficos, Estado::Normal);
        quadro(GFX.get().as_ref().unwrap()).unwrap();

        // Perda persistente: nem uma enxurrada de WM_PAINT antecipa as tentativas.
        let falhar = |_: &Gfx| -> Result<()> { Err(DXGI_ERROR_DEVICE_REMOVED.into()) };
        pintar_com(falhar);
        for n in 1..=ATRASOS.len() {
            assert_eq!(s().graficos, Estado::Esperando(n));
            pintar_com(|_| panic!("desenho durante a espera"));
            temporizador();
            pintar_com(falhar);
        }
        assert_eq!(s().graficos, Estado::Esgotado);
        pintar_com(|_| panic!("tentativas esgotadas"));
        unsafe { SendMessageW(h, WM_DISPLAYCHANGE, WPARAM(32), LPARAM(0)) };
        pintar();
        assert_eq!(s().graficos, Estado::Normal);
        assert!(GFX.get().as_ref().unwrap().valido());
        // A bolinha vermelha precisa voltar a fechar o mesmo HWND.
        unsafe {
            let p = light_center(0);
            let pos = LPARAM(((p.y * s().scale) as isize) << 16 | (p.x * s().scale) as isize);
            SendMessageW(h, WM_LBUTTONDOWN, WPARAM(1), pos);
            SendMessageW(h, WM_LBUTTONUP, WPARAM(0), pos);
            let mut msg = MSG::default();
            assert!(PeekMessageW(&mut msg, h, WM_CLOSE, WM_CLOSE, PM_REMOVE).as_bool());
            assert_eq!(msg.message, WM_CLOSE);
            // Verificar a mensagem sem executar o WM_CLOSE, que gravaria as opções do usuário.
            DestroyWindow(h).unwrap();
            assert!(!IsWindow(h).as_bool());
        }
        *GFX.get() = None;
        s().hwnd = HWND::default();
        app2d::s().wnd = HWND::default();
    }
}
