//! liquid.cpp: desenho D2D do tema macOS Tahoe (Liquid Glass) nos painéis do Shell, por cima do vidro do backdrop:
//! contorno especular e blocos de vidro. Tema = Ajustes > Aparência > Tema (liquid_glass).
#![allow(dead_code)]

use comum::windows::Win32::Graphics::Direct2D::*;
use comum::*;

use crate::backdrop;

/// Tema = macOS Tahoe (liquid_glass), mesmo com a transparência reduzida
pub fn on() -> bool {
    backdrop::current().liquid
}
/// Tema = macOS Golden Gate (liquid_glass + golden_gate): o Tahoe com o que mudou no macOS 27
pub fn golden() -> bool {
    backdrop::current().golden
}
/// Tema = Mac OS X Leopard (leopard=1, sem liquid_glass)
pub fn leopard() -> bool {
    backdrop::current().leopard
}
/// Tema = System 1 (system1=1, sem liquid_glass): o Macintosh de 1984 em preto e branco, sem vidro e sem animação
pub fn system1() -> bool {
    backdrop::current().system1
}
/// o System 1 escolhido no ajustes.txt (lido direto, para quem roda antes do backdrop::reload: o Reduzir movimento)
pub fn system1_ajuste() -> bool {
    crate::shell::setting("liquid_glass", "0") != "1" && crate::shell::setting("system1", "0") == "1"
}
/// System 1 com a mesa pontilhada (system1_pontilhado, padrão ligado): o cinza de 50 % em xadrez de 1 pixel no lugar do
/// papel de parede. É só desenho do Shell: o papel de parede do Windows não muda e volta ao desligar ou sair do tema
pub fn system1_pontilhado() -> bool {
    system1_ajuste() && crate::shell::setting("system1_pontilhado", "1") != "0"
}
/// contorno especular (o vidro "clear": fio branco em volta toda, sem borda escura)
pub unsafe fn rim(dc: &ID2D1RenderTarget, r: RectF, rad: f32, dark: bool, strength: f32, spec: f32, lx: f32, ly: f32) {
    crate::vidro::borda(dc, r, rad, 1.0, dark, strength, true, spec, lx, ly);
}
pub unsafe fn rim0(dc: &ID2D1RenderTarget, r: RectF, rad: f32, dark: bool) {
    rim(dc, r, rad, dark, 1.0, 1.0, -1.0, -1.0);
}
/// bloco/cápsula de vidro sobre um painel de vidro: corpo claro translúcido e o contorno especular
pub unsafe fn tile(dc: &ID2D1RenderTarget, r: RectF, rad: f32, dark: bool, fill: f32) {
    let Ok(br) = dc.CreateSolidColorBrush(&col(1.0, 1.0, 1.0, (if dark { 0.10 } else { 0.42 }) * fill), None) else { return };
    let rr_ = comum::rr(r, rad, rad);
    dc.FillRoundedRectangle(&rr_, &br);
    rim(dc, r, rad, dark, 0.8, 1.0, -1.0, -1.0);
}
