// O mapa-múndi herdado do C++ (mapa_mundi.inc, 768 x 375, 1 bit por ponto) vira um .bin incluído no exe.
include!("../../recursos/recursos.rs");
fn main() {
    recursos();
    let p = std::path::PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("mapa_mundi.inc");
    println!("cargo:rerun-if-changed={}", p.display());
    let t = std::fs::read_to_string(&p).unwrap();
    let ini = t.find("MAPA_BITS").unwrap();
    let ab = t[ini..].find('{').unwrap() + ini;
    let fim = t[ab..].find("};").unwrap() + ab;
    let v: Vec<u8> = t[ab + 1..fim].split(',').map(|s| s.trim()).filter(|s| !s.is_empty()).map(|s| u8::from_str_radix(s.trim_start_matches("0x"), 16).unwrap()).collect();
    assert_eq!(v.len(), 36000);
    std::fs::write(std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("mapa.bin"), v).unwrap();
}
