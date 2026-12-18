//! O estilo do WacOS (Ajustes > Aparência > Tema) num lugar só, para todos os apps: Sequoia, Tahoe (Liquid Glass),
//! Golden Gate e Leopard. A leitura é a do semaforo (ajustes.txt: liquid_glass, golden_gate, leopard).
//!
//! Troca ao vivo: os Ajustes chamam `avisar()` depois de gravar o tema, e todas as janelas de cima recebem a mensagem
//! registrada "WacOSTemaMudou". Os apps do app2d tratam sozinhos (app2d::run relê, troca a fonte e redesenha; o app
//! pode pedir mais com app2d::ao_trocar_tema); quem tem o próprio laço chama `mudou(m)` no wnd_proc.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tema {
    Sequoia,
    Tahoe,
    GoldenGate,
    Leopard,
}

/// o tema atual (relido do disco no máximo a cada 500 ms, ou já depois do aviso)
pub fn atual() -> Tema {
    let e = crate::semaforo::ler(false);
    if e.leopard {
        Tema::Leopard
    } else if e.aqua {
        Tema::GoldenGate
    } else if e.liquid {
        Tema::Tahoe
    } else {
        Tema::Sequoia
    }
}
/// Tahoe ou Golden Gate: os controles de vidro (Liquid Glass)
pub fn vidro() -> bool {
    matches!(atual(), Tema::Tahoe | Tema::GoldenGate)
}
pub fn sequoia() -> bool {
    atual() == Tema::Sequoia
}
pub fn golden_gate() -> bool {
    atual() == Tema::GoldenGate
}
/// System 1 (system1=1 sem liquid_glass): o Mac de 1984 em 1 bit. Por baixo é o Sequoia (atual() devolve Sequoia), e
/// só as peças que sabem do System 1 mudam: barra de menus, menus, Dock, mesa pontilhada e barras de título
pub fn system1() -> bool {
    crate::semaforo::system1()
}

/// a mensagem que vai para todas as janelas quando o tema muda
pub fn msg() -> u32 {
    crate::util::reg_msg("WacOSTemaMudou")
}
/// avisa todos os apps abertos que o tema mudou (os Ajustes chamam depois de gravar o ajustes.txt)
pub fn avisar() {
    crate::semaforo::ler(true);
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(windows::Win32::UI::WindowsAndMessaging::HWND_BROADCAST, msg(), windows::Win32::Foundation::WPARAM(0), windows::Win32::Foundation::LPARAM(0));
    }
}
/// no wnd_proc: true se `m` é o aviso de tema trocado (e o tema já foi relido)
pub fn mudou(m: u32) -> bool {
    if m == 0 || m != msg() {
        return false;
    }
    crate::semaforo::ler(true);
    true
}
/// A fonte do System 1: a ChicagoFLF (Robin Casady, domínio público; icones\system1\ChicagoFLF.ttf), a recriação livre
/// da fonte de sistema de 1984. Não é instalada no Windows: o DirectWrite a lê numa coleção só nossa (colecao_system1).
/// Sem o arquivo, a Tahoma (traço reto, feita para a grade de pixels) no lugar
pub const FONTE_SYSTEM1: &str = "ChicagoFLF";
pub const FONTE_SYSTEM1_RESERVA: &str = "Tahoma";

thread_local! {
    static COLECAO_S1: std::cell::RefCell<Option<(usize, Option<windows::Win32::Graphics::DirectWrite::IDWriteFontCollection>)>> = const { std::cell::RefCell::new(None) };
}
/// a coleção privada com a ChicagoFLF (uma por fábrica do DirectWrite; None se o arquivo não existe ou não abriu)
pub fn colecao_system1(f: &windows::Win32::Graphics::DirectWrite::IDWriteFactory) -> Option<windows::Win32::Graphics::DirectWrite::IDWriteFontCollection> {
    use windows::core::Interface;
    use windows::Win32::Graphics::DirectWrite::*;
    COLECAO_S1.with(|c| {
        let mut c = c.borrow_mut();
        let chave = f.as_raw() as usize;
        if let Some((k, col)) = c.as_ref() {
            if *k == chave {
                return col.clone();
            }
        }
        let col = (|| -> Option<IDWriteFontCollection> {
            let arq = crate::util::install_dir().join("icones").join("system1").join("ChicagoFLF.ttf");
            if !arq.exists() {
                return None;
            }
            let caminho = crate::util::wz(&arq.to_string_lossy());
            unsafe {
                let f5: IDWriteFactory5 = f.cast().ok()?;
                let arquivo = f5.CreateFontFileReference(crate::util::pc(&caminho), None).ok()?;
                let b = f5.CreateFontSetBuilder().ok()?;
                b.AddFontFile(&arquivo).ok()?;
                let conj = b.CreateFontSet().ok()?;
                f5.CreateFontCollectionFromFontSet(&conj).ok()?.cast().ok()
            }
        })();
        *c = Some((chave, col.clone()));
        col
    })
}

// ---------------------------------------------------------------------------- System 1: o quadro inteiro em 1 bit
// Tudo que as telas desenham (ícones vetoriais coloridos, controles, fotos) passa por um limiar no fim do quadro: cada
// pixel vira preto, branco ou transparente. Na GPU (Shell e apps) o quadro é desenhado num bitmap à parte e copiado para
// o de verdade pelo efeito ColorMatrix (cinza com contraste máximo); na CPU (fotos, superfícies DIB) por limiar_1bit.
use windows::core::Interface;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;

/// a matriz de Bayer 8x8 (limiares 0..63) do pontilhado ordenado, a mesma do util::um_bit
pub const BAYER8: [[u8; 8]; 8] = [
    [0, 32, 8, 40, 2, 34, 10, 42],
    [48, 16, 56, 24, 50, 18, 58, 26],
    [12, 44, 4, 36, 14, 46, 6, 38],
    [60, 28, 52, 20, 62, 30, 54, 22],
    [3, 35, 11, 43, 1, 33, 9, 41],
    [51, 19, 59, 27, 49, 17, 57, 25],
    [15, 47, 7, 39, 13, 45, 5, 37],
    [63, 31, 55, 23, 61, 29, 53, 21],
];
/// o quadro em 1 bit na CPU (BGRA pré-multiplicado, `w` pixels por linha): alfa abaixo da metade some; o resto vira
/// preto ou branco pelo brilho, com os meios-tons em pontilhado ordenado
pub fn limiar_1bit(px: &mut [u8], w: usize) {
    let w = w.max(1);
    for (i, p) in px.chunks_exact_mut(4).enumerate() {
        let a = p[3] as f32;
        if a < 128.0 {
            p.copy_from_slice(&[0, 0, 0, 0]);
            continue;
        }
        let l = (0.114 * p[0] as f32 + 0.587 * p[1] as f32 + 0.299 * p[2] as f32) / a;
        let t = (BAYER8[(i / w) & 7][(i % w) & 7] as f32 + 0.5) / 64.0;
        let v = if l >= t { 255 } else { 0 };
        p.copy_from_slice(&[v, v, v, 255]);
    }
}
thread_local! {
    static TMP_1BIT: std::cell::RefCell<Vec<((u32, u32, usize), ID2D1Bitmap1)>> = const { std::cell::RefCell::new(Vec::new()) };
}
/// logo depois do BeginDraw: no System 1 o desenho vai para um bitmap à parte (devolve o alvo de verdade, para o
/// um_bit_termina); fora dele, None e nada muda
pub unsafe fn um_bit_comeca(dc: &ID2D1DeviceContext) -> Option<ID2D1Image> {
    if !crate::semaforo::system1() {
        return None;
    }
    let velho = dc.GetTarget().ok()?;
    let vb: ID2D1Bitmap1 = velho.cast().ok()?;
    let sz = vb.GetPixelSize();
    let (mut dx, mut dy) = (96.0f32, 96.0f32);
    dc.GetDpi(&mut dx, &mut dy);
    let chave = (sz.width, sz.height, dc.as_raw() as usize);
    let tmp = TMP_1BIT.with(|c| {
        let mut c = c.borrow_mut();
        if let Some((_, b)) = c.iter().find(|(k, _)| *k == chave) {
            return Some(b.clone());
        }
        let props = D2D1_BITMAP_PROPERTIES1 { pixelFormat: vb.GetPixelFormat(), dpiX: dx, dpiY: dy, bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET, ..Default::default() };
        let b = dc.CreateBitmap(sz, None, 0, &props).ok()?;
        if c.len() >= 6 {
            c.remove(0);
        }
        c.push((chave, b.clone()));
        Some(b)
    })?;
    dc.SetTarget(&tmp);
    dc.SetDpi(dx, dy);
    dc.Clear(Some(&crate::col(0.0, 0.0, 0.0, 0.0)));
    Some(velho)
}
/// antes do EndDraw: o quadro desenhado no bitmap à parte vai para o alvo de verdade já em 1 bit
pub unsafe fn um_bit_termina(dc: &ID2D1DeviceContext, velho: ID2D1Image) {
    let Ok(tmp) = dc.GetTarget() else { return };
    let (mut dx, mut dy) = (96.0f32, 96.0f32);
    dc.GetDpi(&mut dx, &mut dy);
    dc.SetTarget(&velho);
    dc.SetDpi(dx, dy);
    let mut t = windows::Foundation::Numerics::Matrix3x2::default();
    dc.GetTransform(&mut t);
    dc.SetTransform(&crate::mat::ident());
    if let Some(img) = pontilhado(dc, &tmp, dx) {
        dc.DrawImage(&img, None, None, D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, D2D1_COMPOSITE_MODE_SOURCE_COPY);
    }
    dc.SetTransform(&t);
}
/// a cadeia de efeitos do 1 bit: cinza opaco (ColorMatrix) comparado com a matriz de Bayer ladrilhada
/// (ArithmeticComposite: k·cinza − k·limiar + 1, com corte em 0..1, dá 1 onde o cinza passa o limiar e 0 onde não
/// passa) e o alfa original de volta só com o corte na metade (AlphaMask)
unsafe fn pontilhado(dc: &ID2D1DeviceContext, tmp: &ID2D1Image, dpi: f32) -> Option<ID2D1Image> {
    let mat = |m: [f32; 20]| -> Option<ID2D1Effect> {
        let fx = dc.CreateEffect(&CLSID_D2D1ColorMatrix).ok()?;
        fx.SetInput(0, tmp, true);
        let bytes: Vec<u8> = m.iter().flat_map(|f| f.to_le_bytes()).collect();
        fx.SetValue(D2D1_COLORMATRIX_PROP_COLOR_MATRIX.0 as u32, D2D1_PROPERTY_TYPE_MATRIX_5X4, &bytes).ok()?;
        fx.SetValue(D2D1_COLORMATRIX_PROP_CLAMP_OUTPUT.0 as u32, D2D1_PROPERTY_TYPE_BOOL, &1u32.to_le_bytes()).ok()?;
        Some(fx)
    };
    // o brilho em cinza, sempre opaco (o alfa volta no fim)
    let cinza = mat([0.299, 0.299, 0.299, 0.0, 0.587, 0.587, 0.587, 0.0, 0.114, 0.114, 0.114, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0])?;
    // a máscara: o alfa com corte na metade
    let k = 1000.0f32;
    let o = -(k - 1.0) / 2.0;
    let mascara = mat([0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, k, 0.0, 0.0, 0.0, o])?;
    // a matriz de Bayer num bitmap 8x8 (um texel por pixel da tela) ladrilhado
    let lim = BAYER_BMP.with(|c| -> Option<ID2D1Bitmap1> {
        let mut c = c.borrow_mut();
        let chave = (dc.as_raw() as usize, dpi.to_bits());
        if let Some((k_, b)) = c.as_ref() {
            if *k_ == chave {
                return Some(b.clone());
            }
        }
        let mut px = [0u8; 8 * 8 * 4];
        for y in 0..8 {
            for x in 0..8 {
                let v = ((BAYER8[y][x] as f32 + 0.5) / 64.0 * 255.0).round() as u8;
                px[(y * 8 + x) * 4..(y * 8 + x) * 4 + 4].copy_from_slice(&[v, v, v, 255]);
            }
        }
        let props = D2D1_BITMAP_PROPERTIES1 { pixelFormat: D2D1_PIXEL_FORMAT { format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, dpiX: dpi, dpiY: dpi, ..Default::default() };
        let b = dc.CreateBitmap(D2D_SIZE_U { width: 8, height: 8 }, Some(px.as_ptr() as *const _), 32, &props).ok()?;
        *c = Some((chave, b.clone()));
        Some(b)
    })?;
    let ladrilho = dc.CreateEffect(&CLSID_D2D1Tile).ok()?;
    ladrilho.SetInput(0, &lim, true);
    let lado = 8.0 * 96.0 / dpi;
    let r: [f32; 4] = [0.0, 0.0, lado, lado];
    let rb: Vec<u8> = r.iter().flat_map(|f| f.to_le_bytes()).collect();
    ladrilho.SetValue(D2D1_TILE_PROP_RECT.0 as u32, D2D1_PROPERTY_TYPE_VECTOR4, &rb).ok()?;
    // ArithmeticComposite: resultado = C2·entrada 0 + C3·entrada 1 + C4 (medido: a entrada 0 é a que leva o C2), então
    // −k·limiar + k·cinza + 1
    let arit = dc.CreateEffect(&CLSID_D2D1ArithmeticComposite).ok()?;
    arit.SetInput(0, &ladrilho.GetOutput().ok()?, true);
    arit.SetInput(1, &cinza.GetOutput().ok()?, true);
    let co: [f32; 4] = [0.0, -4096.0, 4096.0, 1.0];
    let cb: Vec<u8> = co.iter().flat_map(|f| f.to_le_bytes()).collect();
    arit.SetValue(D2D1_ARITHMETICCOMPOSITE_PROP_COEFFICIENTS.0 as u32, D2D1_PROPERTY_TYPE_VECTOR4, &cb).ok()?;
    arit.SetValue(D2D1_ARITHMETICCOMPOSITE_PROP_CLAMP_OUTPUT.0 as u32, D2D1_PROPERTY_TYPE_BOOL, &1u32.to_le_bytes()).ok()?;
    let masc = dc.CreateEffect(&CLSID_D2D1AlphaMask).ok()?;
    masc.SetInput(0, &arit.GetOutput().ok()?, true);
    masc.SetInput(1, &mascara.GetOutput().ok()?, true);
    masc.GetOutput().ok()
}
thread_local! {
    static BAYER_BMP: std::cell::RefCell<Option<((usize, u32), ID2D1Bitmap1)>> = const { std::cell::RefCell::new(None) };
}
