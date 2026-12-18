# Third-party notices

## Stage Manager for Windows

The Stage Manager engine in `rust-teste/shell/src/palco.rs` (parking windows off the desktop with a recovery journal, the stage and strip model, the window catalog rules and the foreground handling) is a port (first to C++, now to Rust) of [stage-manager-for-windows](https://github.com/e1roy/stage-manager-for-windows) by e1roy, itself a fork of [renkai9418/stage-bar](https://github.com/renkai9418/stage-bar).

```
MIT License

Copyright (c) 2026 Renkai

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## perfect-freehand

The stroke outline in `src/notas/tinta.h` (pressure-sensitive pen and fountain-pen strokes in the Notes drawing sheet) is a C++ port of [perfect-freehand](https://github.com/steveruizok/perfect-freehand) by Steve Ruiz.

```
MIT License

Copyright (c) 2021 Stephen Ruiz Ltd

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## rust-glass (Liquid lens optics and the "Animações líquidas" interactions)

The "Liquid lens" option (`vidro_lente`) in `rust-teste/shell/src/backdrop_gpu.rs` adapts optics from
[rust-glass](https://github.com/MasterKPG/rust-glass) `glass.wgsl`: the continuous rainbow dispersion, the dark
outline tinted by the body colour, the light spilling onto the edge, the inner glow and the content-tinted rim.

The "Animações líquidas" setting (`vidro_animacoes`) ports more of rust-glass: `rust-teste/comum/src/liquido.rs` adapts
`animation.rs` (springs, `step_within`, `Spring2d`, `SpringRect`), `widgets/thumb.rs` (the thumb that lifts into a
lens and stretches with acceleration), `widgets/press.rs` (press effect, rubber band and press glow),
`widgets/popup.rs` (morph-in and forming blur), `material.rs` (materials, corner shapes) and `paint.rs`
(`Painter::glass`); `rust-teste/comum/src/liquido_gpu.rs` translates `gpu/glass.wgsl`, `gpu/common.wgsl`,
`gpu/blur.wgsl` and `gpu/stats.wgsl` to HLSL (smooth-union fusion, light-tinted shadow, bicubic mip blur,
half-resolution interior, backdrop statistics); the Settings sliders/switches, the kit controls, the Control
Center, the Dock, the app menus, Spotlight, the Finder view switcher, tooltips and toasts use them following
`widgets/slider.rs`, `toggle.rs`, `segmented.rs`, `tab_bar.rs`, `button.rs`, `menu.rs`, `progress.rs` and `toast.rs`.
rust-glass is dual-licensed under MIT or Apache-2.0; WacOS uses it under the MIT license:

```
MIT License

Copyright (c) 2026 Mohammad Amara

Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated
documentation files (the "Software"), to deal in the Software without restriction, including without limitation the
rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, and to permit
persons to whom the Software is furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all copies or substantial portions of the
Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE
WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR
COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR
OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.
```
