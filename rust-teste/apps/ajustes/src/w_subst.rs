//! Ajustes > Teclado > Substituições de Texto, como no macOS: o ajuste text_replacement e a lista atalho → texto do
//! %APPDATA%\Shell\substituicoes.txt (comum::substituicoes). Ao mudar, o Shell recebe ShellAjustesMudaram e relê na hora.
use std::rc::Rc;

use comum::substituicoes::{self as subst, Item};
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::DirectWrite::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

use crate::modelo::*;
use crate::paginas::*;
use crate::paginas2::shell_msg_window;
use crate::{ask_text, button_face, modo_foto, rebuild, set_setting, setting, text, text_raw};

fn lista() -> Vec<Item> {
    if modo_foto() {
        // nada da pessoa na foto
        return [("omw", "On my way!"), ("btw", "by the way"), ("(c)", "©"), ("addr", "1 Infinite Loop, Cupertino, CA 95014, United States of America")].iter().filter_map(|(a, t)| subst::item(a, t)).collect();
    }
    subst::ler(&subst::caminho())
}
fn gravar(v: &[Item]) {
    if modo_foto() {
        return;
    }
    if let Err(e) = subst::gravar(&subst::caminho(), v) {
        let t = wz(&format!("{}\n{e}", tr("Não foi possível salvar a lista.")));
        unsafe { MessageBoxW(crate::window(), pc(&t), pc(&wz(&tr("Substituições de Texto"))), MB_ICONWARNING) };
        return;
    }
    if let Some(sh) = shell_msg_window() {
        unsafe {
            let _ = PostMessageW(sh, reg_msg("ShellAjustesMudaram"), WPARAM(0), LPARAM(0));
        }
    }
    rebuild();
}
/// a lista com `novo` no lugar de `antigo` (ou no fim); outro item com o mesmo atalho sai: fica um texto por atalho
fn com(mut v: Vec<Item>, antigo: Option<&str>, novo: Item) -> Vec<Item> {
    let igual = |a: &str, b: &str| a.to_lowercase() == b.to_lowercase();
    let i = v.iter().position(|x| antigo.is_some_and(|a| igual(&x.atalho, a))).or_else(|| v.iter().position(|x| igual(&x.atalho, &novo.atalho)));
    match i {
        Some(i) => v[i] = novo.clone(),
        None => v.push(novo.clone()),
    }
    let mut ja = false;
    v.retain(|x| !igual(&x.atalho, &novo.atalho) || (*x == novo && !std::mem::replace(&mut ja, true)));
    v
}
/// duas folhas, uma depois da outra: o atalho e o texto
fn pede(antigo: Option<Item>, atalho: &str, aviso: &str) {
    ask_text(
        "Substituir",
        if aviso.is_empty() { "O atalho que você vai digitar, sem espaços. Ex.: omw" } else { aviso },
        "Continuar",
        false,
        Rc::new(move |a: String| {
            let antigo = antigo.clone();
            if subst::item(&a, "x").is_none() {
                pede(antigo, a.trim(), "O atalho precisa ter de 1 a 32 caracteres, sem espaços.");
                return;
            }
            let texto = antigo.as_ref().map(|i| i.texto.clone()).unwrap_or_default();
            ask_text(
                "Por",
                "O texto que entra no lugar do atalho.",
                "Salvar",
                false,
                Rc::new(move |t: String| {
                    if let Some(novo) = subst::item(&a, &t) {
                        gravar(&com(lista(), antigo.as_ref().map(|i| i.atalho.as_str()), novo));
                    }
                }),
                &texto,
            );
        }),
        atalho,
    );
}
fn tirar(atalho: &str) {
    let v: Vec<Item> = lista().into_iter().filter(|x| x.atalho != atalho).collect();
    gravar(&v);
}
/// onde ficam os dois botões da linha (o mesmo no desenho e no clique)
fn botoes(rr: RectF, tf: &IDWriteTextFormat) -> [(RectF, &'static str); 2] {
    let cy = (rr.top + rr.bottom) / 2.0;
    let mut dir = rr.right - 10.0;
    let mut um = |l: &'static str| {
        let w_ = (crate::text_width(l, tf) + if crate::tahoe_on() { 28.0 } else { 22.0 }).max(60.0);
        let b = rf(dir - w_, cy - 11.0, dir, cy + 11.0);
        dir = b.left - 8.0;
        (b, l)
    };
    let r = um("Remover");
    [um("Editar…"), r]
}
const COL: f32 = 110.0;
fn linha(it: Item) -> Row {
    let (i1, i2) = (it.clone(), it);
    let mut r = custom(38.0, move |c: &Ctx, rr: RectF| {
        let bs = botoes(rr, &c.center);
        text_raw(c, &i1.atalho, rf(rr.left + 10.0, rr.top, rr.left + COL, rr.bottom), &c.body, c.text);
        // um texto comprido termina em "…" antes dos botões
        let sobra = bs[0].0.left - 12.0 - (rr.left + COL + 10.0);
        text_raw(c, &cabe(&i1.texto, &c.body, sobra), rf(rr.left + COL + 10.0, rr.top, bs[0].0.left - 8.0, rr.bottom), &c.body, c.text2);
        for (b, l) in bs {
            button_face(c, b, l);
        }
    });
    r = on_click_at(r, move |p: Ponto, rr: RectF| {
        let bs = botoes(rr, &crate::fmt_center());
        if in_rect(&bs[0].0, p.x, p.y) {
            pede(Some(i2.clone()), &i2.atalho, "");
        } else if in_rect(&bs[1].0, p.x, p.y) {
            tirar(&i2.atalho);
        }
    });
    r
}
fn cabe(t: &str, tf: &IDWriteTextFormat, larg: f32) -> String {
    if crate::text_width_literal(t, tf) <= larg {
        return t.to_string();
    }
    // nunca mais letras do que as que cabem com a mais estreita: um texto de 2000 letras não é medido inteiro a cada passo
    let cs: Vec<char> = t.chars().take((larg / 2.0).max(1.0) as usize).collect();
    let (mut a, mut b) = (0, cs.len());
    while a < b {
        let m = (a + b + 1) / 2;
        if crate::text_width_literal(&(cs[..m].iter().collect::<String>() + "…"), tf) <= larg {
            a = m;
        } else {
            b = m - 1;
        }
    }
    cs[..a].iter().collect::<String>().trim_end().to_string() + "…"
}
pub fn pagina() -> Page {
    let mut p = Page::default();
    p.groups.push(g(vec![
        note("Digite o atalho seguido de espaço, pontuação, Enter ou Tab em qualquer app e o texto entra no lugar dele. Não vale em jogos, nos campos de senha do Windows, nos apps de administrador nem com um teclado chinês, japonês, coreano ou vietnamita. O que você digita não é guardado."),
    ], "", ""));
    let v = lista();
    let mut gr = g(vec![], "", "");
    if v.is_empty() {
        gr.rows.push(note("Nenhuma substituição na lista."));
    } else {
        gr.rows.push(custom(28.0, |c: &Ctx, rr: RectF| {
            text(c, "Substituir", rf(rr.left + 10.0, rr.top, rr.left + COL, rr.bottom), &c.note, c.text2);
            text(c, "Por", rf(rr.left + COL + 10.0, rr.top, rr.right - 10.0, rr.bottom), &c.note, c.text2);
        }));
        gr.rows.extend(v.into_iter().map(linha));
    }
    p.groups.push(gr);
    p.groups.push(plain(buttons(vec![("Adicionar…", f0(|| pede(None, "", "")))])));
    p
}
/// o grupo na página Teclado
pub fn grupo() -> Group {
    g(vec![
        toggle("Substituir texto ao digitar", || setting("text_replacement", "0") == "1", |on| set_setting("text_replacement", if on { "1" } else { "0" }), "Um atalho vira um texto: “omw” e espaço escrevem “On my way!”."),
        link_v("Substituições de Texto", || push_page("Substituições de Texto", pagina), 0xE8D2, C_GRAY, || lista().len().to_string()),
    ], "Substituições de Texto", "")
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn editar_e_acrescentar_mantem_um_texto_por_atalho() {
        let i = |a: &str, t: &str| subst::item(a, t).unwrap();
        let v = vec![i("omw", "1"), i("btw", "2")];
        assert_eq!(com(v.clone(), None, i("abc", "3")), vec![i("omw", "1"), i("btw", "2"), i("abc", "3")]);
        assert_eq!(com(v.clone(), None, i("OMW", "3")), vec![i("OMW", "3"), i("btw", "2")]);
        assert_eq!(com(v.clone(), Some("omw"), i("ombw", "1")), vec![i("ombw", "1"), i("btw", "2")]);
        // renomear para um atalho que já existe: o outro sai
        assert_eq!(com(v, Some("omw"), i("btw", "2")), vec![i("btw", "2")]);
    }
}
