//! Win+. e Win+; (o painel de emojis do Windows) no gancho do teclado (principal.rs). A parte B faz o nosso
//! Visualizador de Caracteres (crate::emoji); até lá `nosso()` é false e o gancho deixa a tecla seguir para o Windows,
//! que abre o painel dele como sempre (o "stub" pedido: nada muda para o usuário). Quando o crate::emoji existir:
//! `nosso()` devolve true e `abrir()` chama crate::emoji::abrir(); só este arquivo muda.

/// o gancho fica com o Win+. / Win+; (true) ou deixa o Windows abrir o painel dele (false)
pub fn nosso() -> bool {
    false
}
/// roda na thread da interface (postado pelo gancho)
pub fn abrir() {
    crate::log!("emoji: Win+. pedido, sem o painel do WacOS ainda");
}
