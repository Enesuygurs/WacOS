// Os mesmos parâmetros de ligação da carregadora em C++ (o antigo build.cmd, "janelas"): sem a CRT, entrada direto
// na WacOSEntrada (a DllMain, ver lib.rs) e determinística (/Brepro), para o mesmo código dar sempre o mesmo arquivo:
// cada binário diferente da carregadora ocupa outro lugar na tabela de DLLs de gancho do Windows.
// A VERSIONINFO vem do %WACOS_RES%\WacOSGancho.res / WacOSGancho32.res (tools\recursos.ps1, pelo recursos.rs).
include!("../recursos/recursos.rs");
fn main() {
    recursos();
    let x86 = std::env::var("CARGO_CFG_TARGET_ARCH").map(|a| a == "x86").unwrap_or(false);
    println!("cargo:rustc-cdylib-link-arg=/NODEFAULTLIB");
    // no x86 o ligador procura o nome decorado do __stdcall (o rótulo do global_asm! em lib.rs)
    println!("cargo:rustc-cdylib-link-arg=/ENTRY:{}", if x86 { "WacOSEntrada@12" } else { "WacOSEntrada" });
    println!("cargo:rustc-cdylib-link-arg=/Brepro");
    // sem PDB nem caminho de PDB dentro da DLL
    println!("cargo:rustc-cdylib-link-arg=/DEBUG:NONE");
    println!("cargo:rerun-if-changed=build.rs");
}
