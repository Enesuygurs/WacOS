# Teste de porte do WacOS para Rust

Avaliação feita em 24/11/2026, no branch `claude/rust-port-teste-23da8b`. **Nada disto entra nas builds:**
`build.cmd`, `tools\publicar.ps1`, `bin\` e o C++ em `src\` não foram alterados, e nenhum script de build conhece
a pasta `rust-teste\`.

## Resumo

- Portar para Rust **é viável**: todas as APIs que o WacOS usa existem no crate `windows` da Microsoft (Win32,
  COM, Direct2D, DirectWrite, DirectComposition, WIC, D3D11 e as projeções WinRT, inclusive
  `Windows.Graphics.Capture`, `Windows.UI.Composition`, GSMTC e `UserNotificationListener`).
- O ganho real seria **segurança de memória e menos vazamentos de COM** (o `Release` fica automático). O desenho em
  si (D2D/DWrite) fica praticamente uma tradução linha a linha: a prova de conceito mostra isso.
- O custo é grande: são **~96 mil linhas de C++**, cheias de estado global (`g_*`), callbacks do Win32 e 130
  `std::thread` que passam objetos COM entre threads. Em Rust isso exige reorganizar (o compilador recusa mandar
  objetos COM não ágeis para outra thread). Estimativa: **6 a 9 meses de uma pessoa** para o porte completo, ou
  bem menos se só os apps forem portados.
- **Recomendação:** não reescrever tudo de uma vez. Se for seguir, começar por uma crate comum e pelos apps
  pequenos (Relógio, Time Machine, Calendário...), deixar o Shell para depois e **nunca trocar a
  `WacOSGancho.dll`** (explicação abaixo).

## 1. Tamanho e estrutura do código

| Pasta | Arquivos | Linhas | O que é |
|---|---:|---:|---|
| `src/shell` | 64 | 46 789 | O Shell: Dock, barra de menus, Central de Controle, Ilha, Mission Control, Launchpad, notificações, vidro |
| `src/finder` | 15 | 11 230 | Finder (e `gfx/shadow/textfield/tahoe.cpp`, usados também pelo Ajustes, Notas e Monitor) |
| `src/ajustes` | 5 | 6 222 | Ajustes do Sistema |
| `src/notas` | 4 | 4 778 | Notas |
| `src/janelas` | 3 | 4 380 | `WacOSWindow.dll` (barra de título do Mac nos outros programas) e a carregadora `WacOSGancho.dll` |
| `src/comum` | 24 | 3 617 (+ ~1,3 MB de traduções `.inc`) | Peças comuns: ajustes.txt, idioma, squircle, sombra, símbolos, vidro, Siri... |
| Apps menores (16) | 18 | ~16 000 | Calculadora 2 142, Captura 1 838, Monitor 1 687, Setup 1 496, Preview 1 132, Terminal 984, Calendário 886... |
| `src/menu`, `src/dialogo`, `src/tools`, `src/titulos` | 9 | ~3 200 | Menu de contexto, diálogo de abrir/salvar, ferramentas de teste |
| **Total** | | **~96 400** | 26 executáveis e DLLs (32 e 64 bits) |

### APIs do Windows usadas (contagem no `src/`)

| API | Arquivos | Ocorrências | Em Rust (crate `windows`) |
|---|---:|---:|---|
| Direct2D (`ID2D1*`) | 78 | 1 457 | Igual, tradução direta (ver `barra/src/desenho.rs`) |
| DirectWrite (`IDWrite*`) | 64 | 458 | Igual |
| COM genérico (`CoCreateInstance`) | 52 | 111 | Igual, com `Release` automático |
| `DwmSetWindowAttribute` / `DwmExtendFrame` | 36 / 8 | 157 | Igual |
| `IShellItem` e Shell COM | 28 | 80 | Igual |
| WIC (`IWICImagingFactory`) | 28 | 43 | Igual |
| WinRT (`winrt::`) | 17 | 271 | Projeções geradas; `async` vira `.get()` ou `.await` |
| DirectComposition (`IDComposition*`) | 11 | 106 | Igual |
| `SetWinEventHook` / `SetWindowsHookEx` | 21 / 8 | 48 | Igual; os callbacks viram `extern "system" fn` |
| `SetWindowCompositionAttribute` (não documentada) | 7 | 7 | `GetProcAddress` + `transmute`, como hoje |
| `IPolicyConfig` (não documentada) | 3 | 3 | Declarar à mão com `#[interface]` |
| Efeitos de composição próprios (`winrt::implements<…IGraphicsEffectD2D1Interop>` no `backdrop.cpp`) | 1 | — | `#[implement]` do crate `windows` (funciona, é mais verboso) |
| `Windows.Graphics.Capture`, GSMTC, notificações | 3 / 3 / 2 | — | Projeções WinRT prontas |
| Ganchos de IAT (`PatchIat`) e de vtable do Chrome (`GetBrowserLayoutParams`) | 1 | — | Só com `unsafe` e ponteiros crus: nenhum ganho |

## 2. A prova de conceito (`rust-teste/`)

Duas crates num workspace próprio:

### `barra/` — a barra de menus em Direct2D
- `src/ajustes.rs`: porte do `ajarq` (`src/comum/ajustes_arquivo.h`). Lê `%APPDATA%\Shell\ajustes.txt` com as
  mesmas regras (BOM, `#`, linha sem `=`, espaços no fim), sem o limite de linha do `fgetws` e com a gravação
  atômica `.tmp` + troca. Tem 3 testes (`cargo test`), que gravam só numa pasta temporária.
- `src/desenho.rs`: o `Render` da barra (`src/shell/menubar.cpp`) com as mesmas medidas e cores: 26 pt de altura,
  o logo de quatro quadradinhos (`DrawLogo`), nome do app em negrito, menus, a Central de Controle (`DrawCC`) e o
  relógio em pt-BR; fonte na mesma ordem do `ui::Init` (SF Pro Text, Inter, Segoe UI Variable, Segoe UI); Liquid
  Glass sem fundo, `barra_fundo` e a barra translúcida do Leopard (248 → 204, Lucida Sans Unicode 14).
- `src/main.rs`: `--foto saida.bmp` desenha **fora da tela** (bitmap WIC) e grava a imagem, sem abrir janela;
  `--janela` abre uma janela comum (não é barra do sistema, não reserva espaço). Só **lê** o ajustes.txt; não fala
  com o Shell, não põe ganchos, não usa `SendInput`.

Comparação direta (C++ → Rust), o `DrawLogo`:

```cpp
rt->FillRoundedRectangle(D2D1::RoundedRect(D2D1::RectF(x, y, x + s, y + s), 1.5f, 1.5f), br);
```
```rust
let rr = D2D1_ROUNDED_RECT { rect: ret(x, y, x + s, y + s), radiusX: 1.5, radiusY: 1.5 };
rt.FillRoundedRectangle(&rr, br);
```

### `gancho/` — a carregadora `WacOSGancho.dll` sem CRT
Porte de `src/janelas/gancho.cpp` em `#![no_std]` com `windows-sys`: mesmo mapa (`Local\WacOSGanchoMapa1`), mesma
troca pelo `gen`, mesmos parâmetros de ligação (`/NODEFAULTLIB /ENTRY:DllMain /Brepro`, no `build.rs`), código sem
nenhum caminho de pânico. Não precisou de `memcpy`/`memset` (se um dia precisar, a ligação falha com
"unresolved external", ou seja, o erro aparece na compilação, não dentro do app dos outros).
**Ela não é instalada nem registrada**: serve só para mostrar que dá.

> **Atualização (18/12/2026):** com o C++ fora do repositório, esta crate virou a carregadora de verdade
> (`wacos-gancho`, saída `WacOSGancho.dll`; no i686 o build-rust.ps1 a copia como `WacOSGancho32.dll`), com a
> VERSIONINFO do `tools\recursos.ps1`, `/DEBUG:NONE` e a entrada por um rótulo de `global_asm!` (a `DllMain` não é
> mais exportada). O binário é outro, então ocupa um lugar novo na tabela de ganchos uma vez (até sair e entrar no
> Windows); depois fica igual entre as versões, como a de C++.

> Mas atenção: a carregadora real **não deve ser trocada nunca** — cada binário diferente ocupa outro lugar na
> tabela de ~32 DLLs de gancho do Windows (ver o comentário no `gancho.cpp`). Num porte de verdade ela **fica em
> C++** do jeito que está; a `WacOSWindow.dll` nova (Rust) seria carregada por ela com `LoadLibrary`, sem custo.

### Resultado da compilação (24/11/2026, Rust 1.100.0, alvo MSVC)

Rust instalado com o `rustup` (perfil mínimo, em `%USERPROFILE%\.cargo` e `.rustup`, **sem** mexer no PATH; SHA-256
do `rustup-init.exe` conferido com o publicado). O Build Tools 2022 que o `build.cmd` já usa serviu de ligador.

| Medida | Rust | C++ hoje |
|---|---|---|
| Primeira compilação da barra (do zero, com o crate `windows`) | 16 s | — |
| Recompilação depois de mudar um arquivo | ~5 s | `build.cmd` recompila tudo |
| `barra-teste.exe` (release, LTO, strip) | **220 KB** | apps de 1,5–2,7 MB (CRT estática + ~1,3 MB de traduções) |
| Carregadora de 64 bits | **4 096 bytes** | 4 608 bytes (com informação de versão) |
| Carregadora de 32 bits | **3 072 bytes** | 4 096 bytes |
| Importações da carregadora | só kernel32 (9 funções) e user32 (`CallNextHookEx`) | as mesmas |
| Determinismo (`/Brepro`) | mesmo SHA-256 em duas compilações | idem |
| Início do processo até D2D + DWrite + ajustes prontos | ~1 ms | — |
| Desenho da barra 3024×156 px (escala 2, WIC) | 4–18 ms (o primeiro inclui carregar a fonte) | — |

- A primeira compilação só falhou por uma *feature* esquecida do crate (`Foundation_Numerics`, de que os pincéis
  do D2D dependem): sem ela os métodos `CreateSolidColorBrush` etc. simplesmente não aparecem. Corrigido isso,
  tudo compilou; os **3 testes** do leitor de ajustes passam.
- Fotos em `fotos/` (reduzidas para 1x). `--foto` com o ajustes.txt real leu as 40 chaves (`liquid_glass=1`, `golden_gate=1`), escolheu o SF Pro Text e
  desenhou a barra do Liquid Glass; com `leopard=1` (num ajustes.txt temporário) desenhou a barra clara do Leopard
  em Lucida Sans Unicode. O ajustes.txt de verdade **não foi gravado**.
- **32 bits**: o Rust exporta `GetMsgProc` sem decoração (`GetMsgProc = _GetMsgProc@12`), o mesmo nome que o
  `/EXPORT` do `build.cmd` produz — não precisa de truque nenhum.
- Diferença em relação à de C++: o Rust exporta também a `DllMain` (todo `#[no_mangle]` vira exportação numa
  `cdylib`; o ligador avisa com LNK4216). Inofensivo, mas é um nome a mais visível para antivírus.

Para repetir (com `%USERPROFILE%\.cargo\bin` no PATH da sessão):

```powershell
cd rust-teste
cargo test -p wacos-barra-teste
cargo run --release -p wacos-barra-teste -- --foto barra.bmp --largura 1512 --escala 2
cargo build --release -p wacos-gancho
cargo build --release -p wacos-gancho --target i686-pc-windows-msvc
```

## 3. O que portaria bem

- **Todo o desenho D2D/DWrite/WIC** (1 900 ocorrências): tradução quase mecânica, e os vazamentos de `Release`
  esquecido desaparecem.
- **Apps independentes** (Relógio, Time Machine, Calendário, Contatos, Clima, Lembretes, Música, QuickTime,
  TextEdit, Fotos, Preview, Terminal, Calculadora): cada um é um `main.cpp` de 270 a 2 100 linhas, com pouco
  estado compartilhado — o melhor lugar para começar.
- **Leitura/gravação de arquivos** (ajustes.txt, dock.txt, mesa.txt): `String` sem limite de linha e `rename`
  atômico já resolvem as duas armadilhas que o `ajustes_arquivo.h` corrige à mão.
- **WinRT**: as projeções do crate `windows` cobrem GSMTC, notificações, captura e Composition; o `co_await` vira
  `.await` ou `.get()`.
- **Traduções**: os 12 `idioma_*.inc` podem virar uma tabela gerada no `build.rs`.

## 4. O que é arriscado

| Risco | Por quê | O que fazer |
|---|---|---|
| **DLL injetada em outros processos** (`WacOSWindow.dll`, 64 e 32 bits) | Roda dentro do Chrome, Explorer, Office... Em Rust, qualquer `unwrap`, índice fora do limite ou estouro vira pânico; com `panic=abort` (obrigatório: desde o Rust 1.81 um pânico que atravessa `extern "system"` aborta) o **app do usuário fecha**. Os ganchos de IAT e de vtable do Chrome são `unsafe` puro, sem ganho nenhum. | Portar por último (ou nunca). Se portar: `catch_unwind` em toda entrada, proibir `unwrap`/índices (clippy `indexing_slicing`, `unwrap_used`), testar na VM. |
| **A carregadora `WacOSGancho.dll`** | Trocar o binário gasta lugar na tabela de ganchos (erro 126 de novo). | **Não portar.** Fica em C++, idêntica. (18/12/2026: portada mesmo assim, quando o C++ saiu do repositório; ver a seção `gancho/`.) |
| ~~Exportações de 32 bits~~ | **Verificado: não é problema.** O Rust em `i686` já exporta `GetMsgProc` sem decoração. | — |
| **Antivírus** | Já houve falso positivo com a carregadora em C++ (24/11/2026). Binários Rust são menos comuns e têm histórico próprio de falsos positivos no Defender, ainda mais numa DLL pequena que entra por `SetWindowsHookEx`. | Informação de versão em todo binário (crate `winresource` ou `embed-resource`, usa o `rc.exe` do Build Tools), assinar o código, enviar para análise da Microsoft a cada versão. |
| **Tamanho do binário** | **Medido: não é problema.** A barra de teste (D2D + DWrite + WIC + std) deu 220 KB; as carregadoras, 3–4 KB. Hoje cada app tem ~1,7 MB (CRT estática + ~1,3 MB de traduções embutidas) e o Shell 5,2 MB. | Manter o perfil `release` deste teste; traduções como dado comprimido ou arquivo à parte. |
| **Tempo de compilação** | **Medido:** 16 s do zero para a barra com o crate `windows` (11 *features*), ~5 s depois. O workspace inteiro, com mais *features*, deve ficar em poucos minutos do zero. | Uma crate `wacos-comum` com as *features* fixas e um workspace só (as dependências compilam uma vez). |
| ***Features* do crate `windows`** | Esquecer uma *feature* faz métodos sumirem sem explicação clara (aconteceu aqui com `Foundation_Numerics`). | Lista de *features* centralizada na crate comum. |
| **Threads + COM** | 130 `std::thread` no C++, muitas passando ponteiros COM. Em Rust, interfaces não ágeis não são `Send`: o compilador recusa. | Passar dados (não objetos COM) entre threads, ou `AgileReference`. É onde o porte mais exige reescrever, não só traduzir. |
| **Estado global** | Centenas de `g_*` acessados de callbacks do Win32. Em Rust, `static mut` é desencorajado (vira erro de referência na edição 2024). | `thread_local!` + `RefCell` para o estado da thread da interface (como no `--janela` do teste). |
| **APIs não documentadas** | `SetWindowCompositionAttribute`, `IPolicyConfig`, `NtQuerySystemInformation`, offsets do Chrome. | Mesmo risco do C++; só muda a sintaxe. |
| **Ferramentas do projeto** | `build.cmd`, `publicar.ps1`, as fotos de teste (`--foto`), o vigia e os scripts `tools\vm-*.ps1` esperam os `.exe` atuais. | Durante a transição, `build.cmd` chamaria `cargo build` para os apps já portados; os nomes dos `.exe` ficam os mesmos. |

## 5. Ordem sugerida de porte

1. **`wacos-comum`** (crate de biblioteca): ajustes.txt, idioma (tabelas geradas), squircle, sombra, símbolos,
   fábricas D2D/DWrite, ícones do Dock, dica. Base para todo o resto. *(1–2 semanas)*
2. **Apps pequenos**: Relógio, Time Machine, Contatos, Calendário, Clima, Lembretes, Música, QuickTime, TextEdit,
   Fotos, Forçar Encerrar, Preview. Validam os padrões (janela, DPI, tema, menu). *(3–5 semanas)*
3. **Apps médios**: Calculadora, Terminal, Captura (Graphics.Capture + gancho de teclado), Monitor de Atividade,
   Setup (instalador: WinHTTP, Agendador de Tarefas). *(3–4 semanas)*
4. **Finder + Ajustes + Notas** (dividem `gfx/shadow/textfield/tahoe`): portar juntos. *(6–8 semanas)*
5. **Shell**, módulo a módulo. Caminho mais seguro: compilar os módulos novos em Rust como `staticlib` com funções
   `extern "C"` e ligar no `WacOSShell.exe` atual, trocando um `.cpp` de cada vez (Dock, barra de menus, Central,
   Ilha...), até sobrar só o `main.cpp`. *(12–16 semanas)*
6. **`WacOSWindow.dll`**: por último, e só se valer a pena. *(3–4 semanas + testes na VM)*
7. **`WacOSGancho.dll`**: **não portar.**

## 6. Estimativa de esforço

| Parte | Linhas C++ | Estimativa (1 pessoa) |
|---|---:|---|
| Comum | ~3 600 | 1–2 semanas |
| Apps pequenos e médios | ~19 000 | 6–9 semanas |
| Finder, Ajustes, Notas | ~22 000 | 6–8 semanas |
| Shell | ~47 000 | 12–16 semanas |
| WacOSWindow.dll | ~4 400 | 3–4 semanas |
| **Total** | **~96 000** | **~28–39 semanas (6–9 meses)** |

Com sessões do Claude fazendo a tradução o texto sai bem mais rápido, mas o gargalo é **testar**: cada peça
precisa ser conferida visualmente (fotos `--foto`, VM) para não perder os detalhes de medida que o WacOS tem hoje.
Durante todo o porte, as builds publicadas continuariam saindo do C++.

## 7. Próximo passo, se for continuar

1. ~~Instalar o Rust e compilar este teste~~ — feito (ver "Resultado da compilação").
2. Comparar a foto da barra em Rust com a do Shell, pixel a pixel, no mesmo papel de parede.
3. Portar um app pequeno inteiro (Relógio ou Time Machine) como teste de verdade dos padrões de janela, DPI,
   tema e menu.
4. Decidir entre o porte completo ou só os apps novos em Rust.

## 8. Porte dos apps

Pedido do usuário: portar **todos os apps**, não só um. Continua sendo teste: nada entra no `build.cmd`. Cada app é
uma crate em `apps/<pasta>/` com o **mesmo nome de executável** do C++ (`WacOSCalendar.exe`...), e todos usam a crate
`comum/` (o `app2d.h`, idioma, semáforo, símbolos SF, fonte CJK, ampliação, Leopard, barra de vídeo, rede).

### Situação

| App | C++ (linhas) | Rust (linhas) | `.exe` Rust | `.exe` C++ | Testado com `--foto` |
|---|---:|---:|---:|---:|---|
| Time Machine | 268 | 448 | 1 440 KB | 1 610 KB | sim (Histórico de Arquivos real) |
| Contatos | 464 | 787 | 1 515 KB | 1 726 KB | sim (dados de teste) |
| Relógio | 713 | 1 150 | 1 546 KB | 1 706 KB | sim (mundial e alarmes) |
| Calendário | 886 | 1 430 | 1 589 KB | 1 738 KB | sim (mês, feriados do cache) |
| Lembretes | 754 | 1 222 | 1 533 KB | 1 706 KB | sim (dados de teste) |
| Clima | 702 | 1 035 | 1 553 KB | 1 713 KB | sim (Open-Meteo de verdade) |
| Música | 678 | 1 032 | 1 545 KB | 1 715 KB | sim (pasta Música real; MediaPlayer WinRT) |
| Forçar Encerrar | 451 | 665 | 1 455 KB | 1 654 KB | sim (apps abertos, modo memória) |
| TextEdit | 611 | 984 | 1 470 KB | 1 742 KB | sim (RichEdit) |
| QuickTime Player | 538 + 250 | 806 | 1 448 KB | 1 662 KB | só a barra (`--foto-barra`); o vídeo pede uma janela |
| Fotos | 846 | 1 340 | 1 583 KB | 1 768 KB | sim (biblioteca real com miniaturas) |
| Calculadora | 2 142 | 3 584 | 1 604 KB | 1 860 KB | sim (Básica, Científica, Programador; `--foto-teclas` digita a conta) |
| Pré-Visualização | 1 132 | 1 884 | 1 532 KB | 1 719 KB | sim (PDF de 23 páginas pela Windows.Data.Pdf; imagem com Marcar) |
| Terminal | 984 | 1 853 | 1 492 KB | 1 679 KB | sim (PowerShell de verdade no ConPTY, cores VT) |
| Monitor de Atividade | 1 687 | 2 429 | 1 611 KB | 1 865 KB | sim (361 processos, GPU pelo PDH) |
| Captura de Tela | 1 838 | 2 667 | 1 555 KB | 1 726 KB | barra e sombra sobre tela sintética (não fotografa a tela real) |
| Instalador (Setup) | 1 496 | 2 529 | 448 KB | 423 KB | as 10 telas, claro e escuro (não instala nada) |
| Notas | 4 778 | 6 984 | 1 917 KB | 2 187 KB | lista, galeria, editor rico, tabelas, desenho, Notas Matemáticas (dados de teste) |
| Ajustes do Sistema | 6 222 | 7 591 | 2 183 KB | 2 716 KB | as 32 páginas nos 4 temas, claro e escuro (troca só na memória) |
| Finder | 11 230 | 13 484 | 2 232 KB | 2 557 KB | ícones, lista, colunas, galeria/Cover Flow, Quick Look, Obter Informações, Ir para a Pasta, 4 temas |

- A crate comum tem ~2 500 linhas e substitui ~3 600 de `src/comum` + o que os apps usam do `app2d.h`.
- Os `.exe` em Rust saem **~10 % menores**; quase todo o tamanho é dos dicionários das 12 línguas (como no C++).
- Linhas: ~1,6× as do C++, porque o formatador do Rust quebra as linhas longas do estilo do projeto; em
  conteúdo é praticamente um para um.
- Monitor de Atividade, Notas e Ajustes desenham como o C++, pelo Direct2D sobre DirectComposition
  (`comum::tahoe`, o `gfx`/`tahoe`/`shadow` do Finder): vidro do Tahoe, canto de 26 pt e sombra própria (seção 12).
  Na foto (`--foto`/`--captura`) o desenho vai para uma superfície fora da tela.
- Terminal: num processo com a saída redirecionada (aberto por um script), o filho do ConPTY herdava os canais do pai
  e escrevia fora do pseudoconsole; o porte passa `STARTF_USESTDHANDLES` vazio. O C++ tem o mesmo risco (só não
  aparece porque é aberto pelo Shell).
- O menu de contexto desenhado no estilo macOS (`src/menu`, 1 765 linhas) foi portado em 26/11 (`comum/src/ctxmenu.rs`;
  mesma interface de antes, com `show`, `draw_on` e a reorganização do menu do shell que o Finder usa).

- **Finder** (o maior: `main.cpp` de 7 885 linhas + `info`, `thumbs`, `search`, `tags`, `pastacor`, `padrao`,
  `media`, `drop` e as peças `gfx`/`tahoe`/`shadow`/`textfield`): 23 módulos em `apps/finder/src`, com o vidro, o
  desfoque e a sombra própria do Tahoe pela Composição (`comum::tahoe`, `--foto --gfx`), a **reserva escondida**,
  a busca pelo índice do Windows (ADO, `comum::ado`) e o vídeo do Quick Look na textura D3D11 (seção 12). Ainda de
  fora: os modos **nativo** (`MacFinder.dll`) e **embutido** (`MacDialogo.dll`), do modo nativo abandonado no C++
  (seção 13). O `--foto` do Finder desenha sem criar janela, gera as miniaturas na hora e não grava
  `opcoes.txt`, `favoritos.txt`, `escolher.txt` nem o `ajustes.txt` (conferido pelo md5 antes e depois); o tema da
  foto (`--tema=`) é forçado na memória (`semaforo::forcar`).
- **Linhas do Finder** contam todo `src/finder` (inclui `gfx`, `tahoe`, `shadow` e `textfield`, que no Rust são
  `comum::tahoe` e o `comum::campo`).
- A tabela acima é da primeira rodada (26/11); os tamanhos mudaram um pouco com o que entrou depois (recursos, Composição).

### O que apareceu no caminho (vale para o porte inteiro)

- **Constante esquecida vira curinga**: no `match` do Rust, um nome que não foi importado (`WM_MOUSELEAVE`, que no
  crate `windows` fica em `UI::Controls`) vira uma variável que casa com tudo; o resto da janela parou de receber
  mensagens. O compilador só avisa ("unreachable pattern"). Regra: compilar sem avisos.
- **`#[implement]` (callbacks COM, como o `IMFPMediaPlayerCallback` do QuickTime)** exige a crate `windows-core`
  declarada no próprio app; não basta o `windows` reexportado pela comum.
- **Estado global**: cada app guarda o estado num `Global<App>` (uma célula sem trava, a tradução direta dos `g_*`).
  Com `RefCell` o porte quebraria, porque o Win32 reentra no WndProc (`SendMessage`, `DestroyWindow`, menus).
- **Threads**: em vez de compartilhar `g_all` com mutex como o C++, a thread devolve o resultado inteiro pela
  mensagem (`Box` no `LPARAM`); o compilador recusa passar objetos COM entre threads, e isso força esse desenho.
- **`--foto`**: no Rust a janela fica **escondida** (nada pisca no PC); por isso a base desenha uma vez antes da foto
  e `invalidate()` também desenha no bitmap, para miniaturas e dados que chegam depois aparecerem.

## 9. Porte do Shell (`rust-teste/shell`)

**Situação (26/11/2026): todos os módulos do `src/shell` estão portados**, um `.rs` por `.cpp` (66 módulos,
~61 000 linhas de Rust para ~47 000 de C++). O `pendente.rs`, que guardava a interface dos que faltavam, foi apagado.
Tabela módulo a módulo e as fotos possíveis em `shell/PORTE.md`. O binário (`WacOSShell.exe`) sai com ~5,2 MB,
compila **sem avisos** e não mexe em `build.cmd`, `bin/`, `tools/` nem no C++.

- **Fora do porte**: o modo nativo (o Shell dentro do `explorer.exe`) e o que só roda nele: `barras.rs` ficou só com a
  interface (o `barras::Start` do C++ também não faz nada fora do nativo). A tela de bloqueio do Mac foi portada, mas
  fica sem uso como no C++ (desde 21/11 bloquear usa o do Windows); ativos são a política do Win+L enquanto o Shell
  roda, o vigia (`--vigia`) e o bloqueio do Windows na saída ou queda.
- **Como foi conferido**: só pelo modo foto (`WacOSShell --foto=<png> --painel=...`), que desenha num bitmap sem criar
  janela, sem ganchos e sem gravar nada. A cada foto o md5 de `ajustes.txt`, `dock.txt` e `mesa.txt` foi conferido
  antes e depois (sempre iguais). Fotos novas desta rodada: `bloqueio[:senha|erro]`, `missioncontrol[:aberta]`,
  `widgets[:todos]` e `quicklook:<arquivo>` (texto com rolagem, foto, SVG, pasta, Sequoia/Tahoe/Golden Gate/Leopard).
- **Nunca rodado de verdade**: o Shell em Rust não foi iniciado como shell (a regra do teste proíbe rodá-lo sem
  `--foto` no PC). Ficam sem teste os módulos que só existem em tempo real: ganchos de teclado e mouse, Palco, gênio,
  janelas (DLL), diálogos, atalhos, Mission Control com janelas de verdade (miniaturas do DWM e as fotos pela GPU), o
  vídeo do Quick Look e o preview handler do Office. O PDF do Quick Look também não foi fotografado (não há PDF no
  repositório).
- **Pontos notáveis do porte do Shell**: `fotojanela.rs` junta o `foto.cpp` (PrintWindow da miniatura do DWM) e o
  `fotogpu.cpp` (Windows.Graphics.Capture, uma thread por janela, quadros copiados direto para superfícies do
  DirectComposition); o `dica.h` virou `dica.rs`; o `std::mutex` não é reentrante como a seção crítica do C++ (as
  Pilhas travavam: trocado por um contador atômico); no modo foto o contexto do Direct2D já está dentro de um
  `BeginDraw`, então o desenho fora da tela (papel de parede da tela de bloqueio) troca só o alvo, sem outro
  `BeginDraw`.
- **Próximo passo**: rodar o Shell em Rust numa VM (a `AuthUX-Teste`/Windows Mac) por um dia de uso e comparar com o
  C++ lado a lado, antes de pensar em trocar o executável publicado.

## 10. O resto do `src/` (26/11/2026)

Com isto, **todo o `src/` que vira programa ou DLL tem versão em Rust** (fora o modo nativo do Shell, já citado; as ferramentas de teste de `src/tools` entraram depois, ver a seção 12).

| C++ | Rust | Linhas (C++ → Rust) | Como foi conferido |
|---|---|---|---|
| `src/menu` (menu de contexto) | `comum/src/ctxmenu.rs` (+ `comum/src/gpu.rs`, `vidro.rs`) | 1 765 → 2 466 | Fotos `--painel=menucontexto[:desativado]` do Shell em Sequoia, Tahoe, Golden Gate e Leopard, claro e escuro |
| `src/titulos` (`WacOSTitleBars.exe`) | `apps/titulos` | 107 → 149 (reusa `janelas.rs` e `jogos.rs` do Shell) | Só `--sair`; os ganchos não foram ligados no PC |
| `src/dialogo` (`DialogoMac.dll`) | `dialogo/` | 399 → 652 | Exemplo `dialogoteste` (cria o objeto COM, confere `IFileDialog2`/`IFileDialogCustomize` e os tipos, **sem** `Show`) |
| `src/janelas` (`WacOSWindow.dll`) | `janelas/` | 4 432 → 7 015 | **Só compilada.** Exporta `DllMain`, `GetMsgProc`, `WacOSPropria` e `WacOSHostW`, como a do C++ |

Sobre a `WacOSWindow.dll` em Rust:

- Um `.rs` por pedaço do `macjanela.cpp` (`mj1`…`mj6`, incluídos num módulo só, como o arquivo único do C++),
  `controles.rs` (controles dos diálogos e o alerta do Mac), `sombra.rs` (`sombra.h`) e `sq.rs` (o canto contínuo).
- O que muda por ser DLL dentro de programa dos outros: nada de `thread_local!` (o cache do canto contínuo usa um
  `Mutex`; a varredura por thread usa `TlsAlloc`, como o C++), módulo preso com `GET_MODULE_HANDLE_EX_FLAG_PIN`, e a
  trava de jogos no `DllMain` (recusa carregar em jogo, launcher ou anti-cheat).
- **Não foi injetada em nenhum programa** (nem na VM). Os ganchos de IAT (Window Wobble), o de vtable das abas do Chrome
  e a barra por DirectComposition são `unsafe` puro e só se provam rodando. Antes de usar: testar na VM, e seguir o que
  a seção 4 já diz (proibir `unwrap`/índices nas entradas, `catch_unwind`).
- Sai também em 32 bits (alvo `i686-pc-windows-msvc`, ver a seção 12), para o `rundll32` de 32 bits.

## 11. Correções do main portadas (4d4a898..88055ba, 26/11/2026)

As correções que entraram no C++ depois do ponto de partida deste branch, cada uma no `.rs` equivalente. As traduções
novas ficam num complemento (`comum/idioma/idioma_<código>.inc`, lido pelo `build.rs` junto com o `src/comum`, que não
foi mexido).

| Item | O que | Onde no Rust |
|---|---|---|
| #78 (segurança) | Erro do LogonUserW que não é senha errada **não destrava**: treme, mostra o código, oferece o Hello | `shell/src/bloqueio.rs` |
| #100 (segurança) | `pasta_protegida` (raízes e pastas conhecidas) nunca vão para a Lixeira pelo Dock, pela mesa nem por pasta soltada; tudo no log | `shell/src/shell.rs`, `dock.rs`, `mesa.rs` |
| Dock | App aberto/recente arrastado para os fixos fica fixo | `dock.rs` (layout e soltar) |
| #108 | Pastas do usuário à direita do Dock (`dock-pastas.txt`), menu, clique, soltar para mover | `dock.rs` |
| #35 | Salvar entra na pasta pela barra de endereço (`ComboBoxEx32`) | `dialogs.rs` |
| #68 | `barra_altura` (menor/padrão/maior) e a área de trabalho refeita | `menubar.rs`, `principal.rs`, Ajustes |
| #38 | Siri recebe data, hora, fuso e o tempo do widget | `siri.rs`, `widgets.rs` |
| #71 | `adjust_alpha(0) = 0` e peças com fosco próprio fora do Liquid Glass | `backdrop.rs` |
| #60 | Galeria mostra o espaço do disco, versão curta embaixo do ícone, colunas redimensionáveis (`larguraColuna`) | Finder (`base.rs`, `cover.rs`, `desenho.rs`, `opcoes.rs`, `main.rs`) |
| #84 / #88 / #91 | Ícone do Chrome só em `\google\`; Spotlight acima do Dock a 125 %; `seletor_mac` | `apps.rs`, `spotlight.rs`, `principal.rs`, Ajustes |
| #101 | Sem canto arredondado nem borda colorida em tela cheia | `janelas/` (`mj1`–`mj3`) |
| #102 | `atualizacao_automatica`: baixa e instala sozinho pelo mesmo script | `atualizacao.rs`, Ajustes |
| #116 | App Nap guarda os gerentes de áudio (60 s) e os nomes dos exe (2 min) | `memoria.rs` |
| #117 | Quick Look do Finder lê o texto numa thread ("Carregando…"); app padrão em cache | Finder `quicklook.rs` |
| #115 | Clique na barra lê o HMENU do app numa thread, com prazo de 3 s | `menubar.rs` |
| #99 | Glifos da Central no tamanho do quadro; Mission Control abre num clique simples; Alarme/Cronômetro/Timer abrem o Relógio na aba | `central.rs`, `missioncontrol.rs`, `apps/relogio` |
| #136 / #140 | Sem sombra do Shell em janela de jogo; nota de "Reduzir transparência" | `sombras.rs`, Ajustes |
| #138 / #140 / #150 | Aviso e botão "Ligar" para a transparência do Windows; log no Shell; `logo_barra` (logo do Windows) | `backdrop.rs`, Ajustes, `menubar.rs` |

Sem equivalente no Rust na época: a parte do #140 que limpa `rg::capFailed`/`rg::appRecusada` no `backdrop::Restart`
(o vidro real entrou depois, seção 12, já com o `rg::reiniciar`) e a mudança no `tools/atualizar-github.ps1` (fora do
`rust-teste`, e o script é o mesmo para os dois). O modo foto do Shell ganhou `--ajuste=chave=valor` (só na memória)
para fotografar essas opções.

Depois, do commit cfc7f66 do main (os PRs #146 #147 #148 #151 aplicados à mão):

| Item | O que | Onde no Rust |
|---|---|---|
| #141 | A faixa do Organizador só é reposicionada quando o retângulo, a visibilidade ou a ordem mudaram | `shell/src/palco.rs` |
| #142 | Restaurar do Dock força o quadro e o conteúdo antes de a camada sair (`SWP_ASYNCWINDOWPOS`, sem `RDW_UPDATENOW`); 320 e 260 ms | `shell/src/genio.rs` |
| #143 | `WM_SHOWWINDOW` refaz o recorte e a barra (cantos e semáforo) já ao mostrar | `janelas/src/mj5.rs` |
| #138 | O banner tem o vidro dele (`has_banner_glass`); `host_glass()`/`card_glass()` não pintam o fundo sólido com vidro real | `shell/src/notificacoes.rs` |

## 12. O porte do resto (27/11/2026)

O que ainda faltava depois da seção 11, para **não sobrar nenhum pedaço do C++ sem versão em Rust** (fora o modo nativo,
abandonado em 12/11/2026). Commits 2a6e334 … deste branch.

| C++ | O que | Onde no Rust |
|---|---|---|
| `finder/gfx.cpp`, `tahoe.h`, `shadow.cpp` | Direct2D sobre DirectComposition, o vidro do Tahoe pela Composição (HostBackdropBrush + desfoque + saturação), bordas de rolagem, sombra do Mac | `comum/src/tahoe.rs` (+ `squircle.rs`); Finder, Notas, Monitor e Ajustes desenham por ele como no C++ |
| `shell/backdrop.cpp` (vidro real) | A tela capturada por baixo (Windows.Graphics.Capture), lente com refração (mapa de Snell), aberração cromática, brilho; `reiniciar`, trim de memória da GPU | `shell/src/backdrop_rg.rs` |
| `shell/ampliar.cpp`, `verde.cpp` | Zoom/fechar animados pedidos pela DLL; menu do botão verde e o tiling do Tahoe | `shell/src/ampliar.rs`, `verde.rs`, mensagens em `principal.rs` |
| `shell/launchpad.cpp`, `revelar.cpp` | Launchpad e Revelar animados pelo compositor (DirectComposition anima sozinho) | `launchpad.rs`, `revelar.rs` |
| `shell/mesa.cpp` | `papel` (o papel de parede para o vidro real) | `mesa.rs` |
| Menu do shell do Windows | Mesa (ícones e "Mais Opções do Windows…" no vazio), Launchpad (com Ocultar/Alterar Ícone/Renomear por cima) e Spotlight (com "Mostrar no Finder"/"Ocultar do Launchpad") usam o menu do shell com as extensões, no visual do Mac | `mesa.rs`, `launchpad.rs`, `spotlight.rs` |
| Windows Search por ADO | Finder (busca e "Buscar por") e Spotlight (enquanto o índice próprio é feito) consultam o `SystemIndex` pelo `ADODB.Connection` (IDispatch) | `comum/src/ado.rs` |
| `finder` (reserva, vídeo) | Finder da reserva escondido (`--reserva`, `WM_COPYDATA 'ARQV'`), vídeo do Quick Look direto na textura da GPU | Finder `main.rs`, `media.rs` |
| `vidro::Borda` | A borda completa (fio, brilho dos cantos) nos ícones e no controle deslizante do Ajustes | `apps/ajustes` (usa `comum::vidro::borda`) |
| `dialogo.cpp` (QueryInterface) | Interfaces que o embrulho não conhece vão para o diálogo original, e `IFileDialog2` só aparece se o original tem | `dialogo/src/lib.rs` (`gancho_qi`: cópia das vtables do objeto com o QueryInterface e o Release trocados) |
| `src/tools` | `DialogoTeste`, `BandejaTeste`, `MenuTeste`, `perfil`, `svg2png` | `ferramentas/` |
| `WacOSWindow32.dll` | A DLL das janelas em 32 bits: exporta `GetMsgProc`, `WacOSHostW` e `WacOSPropria` sem decoração (o rustc gera o `.def`, o mesmo efeito dos `/EXPORT` do C++); `comum::util::{get,set}_wlp`/`_clp` no lugar de `Get/SetWindowLongPtrW` e `Get/SetClassLongPtrW`, que não existem em 32 bits | `janelas/` com `cargo build --release --target i686-pc-windows-msvc -p wacos-janelas` |

Conferido:

- DialogoMac: o exemplo `dialogoteste` (cria o objeto COM pela DLL, **sem** `Show`) confirma o embrulho, o
  `IOleWindow` vindo do original pelo gancho do QueryInterface, a identidade do `IUnknown`, os controles extras e a
  soltura (sem queda no Release).
- `svg2png` converteu `icones/simbolos/accessibility.svg` (PNG certo); `MenuTeste --dump` leu o menu de um arquivo
  (7-Zip, Abrir com...); `perfil` amostrou um processo de teste. A busca por ADO devolveu resultados reais (só leitura).
- Fotos do Finder pelo caminho da Composição (`--foto --gfx`), do Ajustes (Aparência, Tahoe) e do Shell (barra,
  notificações, menu da mesa) com o md5 de
  `ajustes.txt`, `dock.txt` e `mesa.txt` igual antes e depois.

**Sem teste de verdade** (só existem rodando, e a regra deste teste proíbe rodar o Shell sem `--foto` ou injetar a
DLL): o vidro real, o ampliar e o verde, os caminhos do compositor do Launchpad e do Revelar, o Finder da reserva, o
vídeo pela GPU, o menu do shell nos três lugares, o `Show` do DialogoMac e o `DialogoTeste` (abririam a janela na
tela), a `BandejaTeste` (troca o `Shell_TrayWnd`) e a `WacOSWindow.dll` de 32 bits.

**Fica de fora**, de propósito: o modo nativo (Shell dentro do `explorer.exe`, MacBarra, `MacFinder.dll`,
`MacDialogo.dll`), abandonado no C++ e que o `build.cmd` não compila mais.

Depois, do main (be73d1e e o PR #153, e3adbf8):

| Item | O que | Onde no Rust |
|---|---|---|
| #155 | Win+F e Ctrl+Win+F com o QuickTime na frente (`QuickTimeJanela`): o mesmo `WM_KEYDOWN 'F'` do botão de tela cheia, teclas engolidas | `shell/src/principal.rs` |
| #154 | Controles "HDR" (liga/desliga a cor avançada em todas as telas que aceitam; sem tela HDR abre `ms-settings:display`) e "Ajustes de Tela" na galeria da Central; tradução nova | `shell/src/central.rs`, `comum/idioma/*.inc` |
| #152 | Alt segurado revela a barra de caminho (some ao soltar ou ao perder o foco); soltar arquivos num trecho da barra move/copia para aquela pasta, com o trecho destacado | Finder `rodape.rs`, `drop.rs`, `estado.rs`, `main.rs`, `lateral.rs`, `opcoes.rs` |

De quebra: a foto da Central (`--painel=central`) travava no `.get()` do GSMTC na thread principal; a leitura da mídia
agora vai numa thread com prazo de 3 s. Sem teste de verdade: o atalho do QuickTime, o HDR (mudaria a tela) e o Alt e
o soltar no Finder (precisam de janela e teclado de verdade).

Depois, do main (f1f20e6: issues #173 #174 #160 #172 e os PRs #177 #168 #167 #175 #178):

| Item | O que | Onde no Rust |
|---|---|---|
| #173 | Win+A abre a Central de Controle e Win+N a Central de Notificações (`ShellAbrirPainel` 9/10) | `shell/src/principal.rs` |
| #174 | Os `WacOS*.exe` da pasta do Shell entram no Launchpad quando não há atalho no Menu Iniciar (abrem pelo exe); aviso da Economia de energia do Windows em Transparência (`SystemStatusFlag == 1`) | `shell/src/launchpad.rs`, Ajustes `paginas2.rs` |
| #160 | `jogo::vidro_pausado()`: o modo jogo só tira o vidro real enquanto o jogo está na frente | `shell/src/jogo.rs`, `backdrop.rs` |
| #172 | `IAudioEndpointVolumeCallback` + `IMMNotificationClient` (`#[implement]`): volume mudado por fora mostra o aviso (ou a Ilha); as mudanças do Shell levam o contexto `CTX_SHELL`; `aviso_volume_fora=0` desliga | `shell/src/som.rs` |
| #177 | Monitor com app em tela cheia fica sem a barra quando o foco vai para outro monitor (`FS_JANELA`; `menubar::set_fullscreen` recebe a janela) | `principal.rs`, `menubar.rs`, `bloqueio.rs` |
| #168 | Nome dos ícones da mesa escuro sobre papel de parede claro (`label_on_light`, brilho médio > 0,72) | `shell/src/mesa.rs` |
| #167 | Ajuste `ocultar_windows` (Experimental) tira o Windows do Sobre (Ajustes e "Sobre Este Mac") | Ajustes `paginas.rs`, `paginas3.rs`; `shell/src/sobre.rs` |
| #175 | Miniaturas das janelas minimizadas no Dock não piscam: a janela delas cobre a faixa inteira e fica acima do vidro | `shell/src/dock.rs` |
| #178 | Bateria dos dispositivos Bluetooth: cfgmgr32 (`DEVPKEY` da bateria no BTHENUM/BTHLE), WinRT BLE (`System.Devices.BatteryLife` ou o GATT Battery Level), na Central e na barra de menus (menu do Bluetooth > "Mostrar na barra de menus", `barra_baterias_bt`) | `shell/src/central.rs`, `menubar.rs`, `comum/Cargo.toml` (recursos Devices_*) |

Traduções novas nos 11 `comum/idioma/*.inc`. Conferido: compila; 37/37 fotos; a página Experimental mostra "Ocultar
menções ao Windows" traduzido. Sem teste ao vivo ainda: Win+A/N, o aviso de volume de fora, a bateria Bluetooth na
barra, o modo jogo e a tela cheia com dois monitores.

## 13. A edição em Rust separada e a lista de testes (27/11/2026)

Pedido do usuário: portar **tudo** e fazer da versão em Rust uma versão à parte, testando tudo.

**Instalação à parte** (`comum/src/edicao.rs`): `%LOCALAPPDATA%\Programs\WacOS-Rust`, tarefa de login `WacOS-Rust`,
"WacOS (Rust)" em Aplicativos instalados e no Menu Iniciar, ProgIDs `WacOSRust.*` para Música e QuickTime. O
instalador só fecha os processos da própria pasta (nunca o WacOS do C++ aberto), a desinstalação só apaga o que é
dela (tarefas, `Applications\<exe>` que aponta para ela, Winlogon só se for o dela; os ajustes em `%APPDATA%\Shell`,
que são os mesmos do C++, ficam se o C++ estiver instalado), e **nada se atualiza pelo GitHub** (as releases são do
C++). O `migrar.rs` (SequoiaShell → WacOS do C++) não roda nesta edição.

**Build próprio**: `rust-teste\build-rust.ps1` (não usa `build.cmd`, `tools\publicar.ps1` nem `bin\`). Gera os
ícones e o VERSIONINFO pelo mesmo `tools\recursos.ps1` numa pasta própria (`target\res`) e compila com o `rc` do SDK;
o manifesto (`recursos\app.manifest`: asInvoker, PerMonitorV2, Windows 10/11; Common Controls 6 no Finder e no
MenuTeste, como os `#pragma` do C++) entra em todo `.exe` pelo `recursos\build.rs`. Monta
`rust-teste\dist\WacOS-Rust` como o pacote do C++: `WacOSSetup.exe` + `bin\` (+ `WacOSWindow32.dll`, alvo i686) +
`icones\` do repositório + `sons\` e o cursor copiados da instalação do C++ (não estão no repositório) +
`ferramentas\`. A carregadora `WacOSGancho(32).dll` é a do C++ (determinística). ~83 MB.

**DLLs nos programas dos outros**: as 28 entradas da `WacOSWindow.dll` (procs, ganchos, callbacks, exportadas)
passam por `guarda` (catch_unwind, valor neutro no pânico), compiladas com o perfil `dll` (panic = "unwind");
`Mutex` envenenado não derruba mais. Falta o mesmo nos métodos COM da `DialogoMac.dll` (hoje um pânico ali encerra o
programa) e conferir à mão os índices nas entradas.

**Ainda não portado**: o modo nativo (Shell dentro do `explorer.exe`, MacBarra, `MacFinder.dll`, `MacDialogo.dll`,
`barras.rs` completo e o modo embutido do Abrir/Salvar). Abandonado no C++ em 12/11/2026 (o ponteiro do mouse sumia
no PC); as fontes estão em `docs\nativo-fontes-2026-11-12.zip`. Só seria testável numa VM.

### Lista de testes

Legenda: ✅ passou · ❌ falhou · 🔧 corrigido · ⏳ não testado ainda · ➖ fora do porte

Decisão do usuário (27/11/2026): sem VM; testar **tudo no PC real**, com volta garantida para o C++, porque a edição
em Rust vai substituir a do C++ no futuro. O modo nativo fica fora (abandonado, como no C++).

**Kit de teste** (`rust-teste\teste-pc`, copiado com BOM para `C:\Users\Public\wacos-rust` pelo `instalar-kit.ps1`; tudo
roda pelo WMI ou pelo `.vbs`, fora do contêiner do app do Claude, que vê uma cópia virtualizada de `%APPDATA%` e do
HKCU; o Winlogon Shell real é `explorer.exe`, o visto daqui era outro):
- `backup.ps1`: `%APPDATA%\Shell` inteiro + hashes, 10 chaves do HKCU (Abrir/Salvar 64/32 bits, `Applications\WacOS*`,
  `Directory`/`Drive`/`Folder\shell`) por `reg export`, e o Winlogon Shell.
- `volta-cpp.ps1` / `volta-cpp.vbs` (escondido): fecha todos os processos do Rust (`WacOS-Rust`, `rust-teste`, o
  rundll32 da DLL de 32 bits), tira as tarefas da edição em Rust, devolve o registro e os dados do backup
  (robocopy /MIR, conferido por hash) e abre o WacOS do C++ (`Start-ScheduledTask WacOS`; se não subir, o exe).
- `conferir.ps1`: C++ rodando, nada do Rust, registro e dados iguais ao backup.
- `copiar-rust.ps1`: só copia o pacote para `Programs\WacOS-Rust` (sem tarefa, registro ou atalho).
- `fotos.ps1`: 37 fotos da edição instalada, sem conteúdo pessoal (pasta de amostra, dados de teste).
- `troca-rust.ps1` (arriscado, só com o "pode" do usuário): backup, volta automática marcada (tarefa de uma vez),
  `--sair` no C++, abre o Shell do Rust (`--sem-janelas`: sem DLL nos programas, a não ser com `-ComJanelas`).

| Área | Teste | Estado |
|---|---|---|
| Kit | Backup + volta-cpp com o C++ ativo: nada do Rust fechado, registro e dados iguais ao backup, C++ seguiu rodando | ✅ |
| Kit | troca-rust (27/11 13:23): backup, `--sair` no C++, Finder da reserva fechado, Shell do Rust no ar em 4 s | ✅ |
| Kit | volta-cpp com o C++ fechado, pela volta automática (13:33): 5 processos do Rust fechados, registro e dados iguais ao backup (hash), C++ aberto pela tarefa WacOS, Explorador não mexido | ✅ |
| Instalação | Pacote copiado para `Programs\WacOS-Rust` (1155 arquivos), `Programs\WacOS` intocado | ✅ |
| Instalação | Ícones do pacote: faltavam `leopard\` e `goldengate\` (Ajustes Leopard sem ícones) | 🔧 |
| Fotos | 37/37 da edição instalada (Shell 4 temas + 12 painéis, Finder 5, Ajustes, 14 apps, instalador), ajustes reais só lidos; registro igual; dados iguais fora o `indice.db.vivo` (marca do índice que o Shell do C++ grava a cada volta) | ✅ |
| Fotos | Central (`--painel=central`) travava no GSMTC | 🔧 |
| Fotos | Menu da mesa da foto com "Alterar o Papel de Parede…"/"Etiquetas…" sem tradução | 🔧 |
| Build | `build-rust.ps1`: 26 `.res`, ícone/versão/manifesto nos `.exe`, `WacOSWindow32.dll` exportando os nomes do C++ | ✅ |
| DLLs | Guarda (catch_unwind) nas 28 entradas da `WacOSWindow.dll` e nos 69 métodos/exportadas da `DialogoMac.dll` | ✅ (compila; sem pânico de prova) |
| Instalador | Telas (`--foto`) do pacote `dist\WacOS-Rust` | ✅ |
| Instalador | Instalar pelo `WacOSSetup` em `WacOS-Rust`, atualizar, desinstalar sem tocar no C++ | ⏳ |
| Instalador | Trocar C++ → Rust → C++ (ajustes mantidos) | ⏳ |
| DialogoMac | Objeto COM, embrulho, IOleWindow do original (sem `Show`) | ✅ |
| DialogoMac | Abrir/Salvar de verdade num programa | ⏳ |
| Ferramentas | `svg2png`, `MenuTeste --dump`, `perfil` | ✅ |
| Busca | Windows Search por ADO (Finder) | ✅ |
| Shell | 10 min como shell de verdade (sem a DLL): barra, Dock (13 apps), mesa com 5 ícones, widgets, ilha, bandeja própria (6 ícones), Launchpad (277 apps), Finder, Central, notificações, Ajustes (troca de tema e vidro real ao vivo), Mission Control preparado; nenhum pânico | ✅ |
| Shell | `EndDraw 88990012` (D2DERR_WRONG_FACTORY) ~75/s: o contexto da GPU vinha de uma fábrica D2D e as geometrias/traços do `ui::d2d()` de outra; agora uma só (`ui.rs`) | 🔧 (prova: `ferramentas/examples/fabrica.rs` dá 88990012 com duas fábricas e ok com uma; ao vivo 0 erros) |
| Shell | Central de Controle e Notificações (Golden Gate) com os cartões vazios, só o vidro; Dock sumido no Leopard (a prateleira é geometria): o mesmo EndDraw 88990012 (o quadro inteiro era descartado) | 🔧 |
| Kit | troca-rust com `-ComJanelas`: `Start-Process -ArgumentList @()` falha e o Shell do Rust não abria (o C++ já estava fechado; aberto à mão pelo WMI) | 🔧 |
| Shell | Cursor do Leopard não achado: o `copiar-rust` não punha `cursor-leopard\Leopard` em `cursor\Leopard` como o WacOSSetup | 🔧 |
| Shell | Sessão inteira | ⏳ |
| Shell | Atalhos (Win+Q/H/W, Win+F no QuickTime, Ctrl+Win+Q, Win+Espaço) | ⏳ |
| Shell | Palco, gênio, vidro real, Launchpad, Revelar, Mission Control | ⏳ |
| Shell | Menu do shell na Mesa/Launchpad/Spotlight, HDR | ⏳ |
| Finder | Alt revela a barra de caminho, soltar num trecho, reserva, vídeo do Quick Look | ⏳ |
| DLL | As duas DLLs importavam `GetWindowSubclass` por nome (windows-rs); o comctl32 5.82 só o tem pelo ordinal 411: a de 32 bits não carregava (erro 127, o rundll32 abria a caixa de erro e saía) e a de 64 bits só carregava em programas que já tinham o comctl32 6. Agora pelo ordinal (raw-dylib, nome próprio para o linker não pegar o `__imp_` do windows-targets); conferido: as 3 DLLs do pacote carregam em 32/64 bits sem importação faltando | 🔧 |
| DLL | `WacOSWindow.dll` em programas de 64 bits (Chrome, Claude, Discord pela carregadora) | ✅ (13:46–14:01, nenhum programa caiu) |
| DLL | Chrome 158.0.8127.37 sem espaço para os botões do Mac (`MacJanelaRecusa` ≠ 0, igual no C++): a tabela do gancho das abas só tinha a 157. Medido sem o `.pdb`: a única função com a assinatura da 157 (0x3706430), único ponteiro para ela no slot 123 da tabela em 0x103506d8; com a linha nova, `MacJanelaRecusa=0` e o ˅ posto nas 3 janelas, Chrome respondendo. O C++ precisa da mesma linha em `g_ganchos` | 🔧 |
| DLL | `WacOSWindow32.dll` pelo rundll32 de 32 bits: hospedeiro no ar, sem janela | ✅ (13:46–14:21) |
| Shell | Teste completo com a DLL (14:01–14:21): Central e Dock do Leopard certos (confirmado pelo usuário), Chrome com os botões do Mac, nenhum programa caiu; volta automática às 14:21 com registro e dados iguais ao backup | ✅ |
| DLL | Aba travada no Chrome: o Windows põe a janela "fantasma" (Não está respondendo) com a barra dele; igual no C++ (a DLL não desenha na fantasma) | ➖ igual no C++ → 🔧 a pedido do usuário: a DLL chama `DisableProcessWindowsGhosting` no programa que ganha a barra do Mac (a janela travada fica como estava, com a barra) e a vigia não esconde mais as nossas janelas nesse caso. Compila e carrega em 32/64 bits; ⏳ ao vivo (precisa de uma aba travada) |
| Nativo | Modo nativo | ➖ |
