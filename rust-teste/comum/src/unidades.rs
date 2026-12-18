//! Unidades de medida: a tabela do Converter da Calculadora, e a leitura de frases como "5 ft in cm", "20 °C para °F"
//! ou "1 h 30 min" usada pelo Spotlight (conversões e timers). Tudo local, sem moedas (precisariam de cotação).

use std::f64::consts::PI;

use crate::idioma;

pub struct Unidade {
    /// nome em português (chave do dicionário)
    pub nome: &'static str,
    pub simbolo: &'static str,
    /// o símbolo também passa pelo dicionário ("xíc.", "sem")
    pub traduz_simbolo: bool,
    /// quanto vale na unidade base da categoria (as temperaturas têm deslocamento: ver `converte`)
    pub fator: f64,
    /// outras formas digitadas, em minúsculas e separadas por '|'
    pub apelidos: &'static str,
}
pub struct Categoria {
    pub nome: &'static str,
    pub unidades: &'static [Unidade],
}

const fn u(nome: &'static str, simbolo: &'static str, fator: f64, apelidos: &'static str) -> Unidade {
    Unidade { nome, simbolo, traduz_simbolo: false, fator, apelidos }
}
const fn ut(nome: &'static str, simbolo: &'static str, fator: f64, apelidos: &'static str) -> Unidade {
    Unidade { nome, simbolo, traduz_simbolo: true, fator, apelidos }
}

pub const COMPRIMENTO: usize = 0;
pub const TEMPERATURA: usize = 2;
pub const TEMPO: usize = 6;

/// a ordem é a da Calculadora, que guarda os índices da categoria e das unidades escolhidas
pub static CATEGORIAS: [Categoria; 9] = [
    Categoria {
        nome: "Comprimento",
        unidades: &[
            u("Metros", "m", 1.0, "metro|meter|meters|metre|metres"),
            u("Quilômetros", "km", 1000.0, "quilometro|kilometer|kilometers|kilometre|kilometres|kms"),
            u("Centímetros", "cm", 0.01, "centimetro|centimeter|centimeters|centimetre|centimetres|cms"),
            u("Milímetros", "mm", 0.001, "milimetro|millimeter|millimeters|millimetre|millimetres"),
            u("Milhas", "mi", 1609.344, "milha|mile|miles"),
            u("Jardas", "yd", 0.9144, "jarda|yard|yards|yds"),
            u("Pés", "ft", 0.3048, "pe|foot|feet"),
            u("Polegadas", "in", 0.0254, "polegada|inch|inches|pol"),
            u("Milhas Náuticas", "nmi", 1852.0, "milha nautica|nautical mile|nautical miles"),
        ],
    },
    Categoria {
        nome: "Massa",
        unidades: &[
            u("Quilogramas", "kg", 1.0, "quilograma|quilo|quilos|kilogram|kilograms|kilo|kilos|kgs"),
            u("Gramas", "g", 0.001, "grama|gram|grams|gr"),
            u("Miligramas", "mg", 1e-6, "miligrama|milligram|milligrams"),
            u("Toneladas", "t", 1000.0, "tonelada|tonne|tonnes|metric ton|metric tons"),
            u("Libras", "lb", 0.45359237, "libra|pound|pounds|lbs"),
            u("Onças", "oz", 0.028349523125, "onca|ounce|ounces"),
            u("Stones", "st", 6.35029318, "stone"),
        ],
    },
    Categoria {
        nome: "Temperatura",
        unidades: &[
            u("Celsius", "°C", 0.0, "c|ºc|centigrade|degrees celsius|graus celsius"),
            u("Fahrenheit", "°F", 0.0, "f|ºf|degrees fahrenheit|graus fahrenheit"),
            u("Kelvin", "K", 0.0, "kelvins"),
        ],
    },
    Categoria {
        nome: "Volume",
        unidades: &[
            u("Litros", "L", 1.0, "litro|liter|liters|litre|litres"),
            u("Mililitros", "mL", 0.001, "mililitro|milliliter|milliliters|millilitre|millilitres"),
            u("Metros Cúbicos", "m³", 1000.0, "metro cubico|m3|m^3|cubic meter|cubic meters|cubic metre|cubic metres"),
            u("Galões (EUA)", "gal", 3.785411784, "galao|gallon|gallons"),
            u("Quartos (EUA)", "qt", 0.946352946, "quart|quarts"),
            ut("Xícaras (EUA)", "xíc.", 0.2365882365, "xicara|cup|cups"),
            u("Onças Fluidas (EUA)", "fl oz", 0.0295735295625, "onca fluida|fluid ounce|fluid ounces"),
            ut("Colheres de Sopa", "c. sopa", 0.01478676478125, "colher de sopa|tbsp|tablespoon|tablespoons"),
        ],
    },
    Categoria {
        nome: "Área",
        unidades: &[
            u("Metros Quadrados", "m²", 1.0, "metro quadrado|m2|m^2|sqm|square meter|square meters|square metre|square metres"),
            u("Quilômetros Quadrados", "km²", 1e6, "quilometro quadrado|km2|km^2|square kilometer|square kilometers|square kilometre|square kilometres"),
            u("Hectares", "ha", 1e4, "hectare"),
            u("Acres", "ac", 4046.8564224, "acre"),
            u("Pés Quadrados", "ft²", 0.09290304, "pe quadrado|ft2|ft^2|sq ft|sqft|square foot|square feet"),
            u("Centímetros Quadrados", "cm²", 1e-4, "centimetro quadrado|cm2|cm^2|square centimeter|square centimeters|square centimetre|square centimetres"),
        ],
    },
    Categoria {
        nome: "Velocidade",
        unidades: &[
            u("Quilômetros por Hora", "km/h", 1.0 / 3.6, "quilometro por hora|kmh|kph|kilometer per hour|kilometers per hour|kilometres per hour"),
            u("Metros por Segundo", "m/s", 1.0, "metro por segundo|mps|meter per second|meters per second|metres per second"),
            u("Milhas por Hora", "mph", 0.44704, "milha por hora|mile per hour|miles per hour"),
            u("Nós", "kn", 1852.0 / 3600.0, "no|knot|knots|kt|kts"),
        ],
    },
    Categoria {
        nome: "Tempo",
        unidades: &[
            u("Segundos", "s", 1.0, "segundo|second|seconds|sec|secs|seg"),
            u("Minutos", "min", 60.0, "minuto|minute|minutes|mins"),
            u("Horas", "h", 3600.0, "hora|hour|hours|hr|hrs"),
            u("Dias", "d", 86400.0, "dia|day|days"),
            ut("Semanas", "sem", 604800.0, "semana|week|weeks|wk"),
            ut("Anos", "anos", 31557600.0, "ano|year|years|yr|yrs"),
        ],
    },
    Categoria {
        nome: "Dados",
        unidades: &[
            u("Bytes", "B", 1.0, "byte"),
            u("Bits", "bit", 0.125, ""),
            u("Kilobytes", "KB", 1e3, "kilobyte"),
            u("Megabytes", "MB", 1e6, "megabyte"),
            u("Gigabytes", "GB", 1e9, "gigabyte|gigs"),
            u("Terabytes", "TB", 1e12, "terabyte"),
            u("Kibibytes", "KiB", 1024.0, "kibibyte"),
            u("Mebibytes", "MiB", 1048576.0, "mebibyte"),
            u("Gibibytes", "GiB", 1073741824.0, "gibibyte"),
        ],
    },
    Categoria {
        nome: "Ângulo",
        unidades: &[u("Graus", "°", 1.0, "grau|degree|degrees|deg"), u("Radianos", "rad", 180.0 / PI, "radiano|radian|radians"), u("Grados", "grad", 0.9, "grado|gradian|gradians|gon")],
    },
];

impl Unidade {
    pub fn simbolo(&self) -> String {
        if self.traduz_simbolo {
            idioma::tr(self.simbolo)
        } else {
            self.simbolo.to_string()
        }
    }
}

/// `v` da unidade `de` na unidade `para` da mesma categoria
pub fn converte(cat: usize, de: usize, para: usize, v: f64) -> f64 {
    if cat == TEMPERATURA {
        let k = match de {
            0 => v + 273.15,
            1 => (v - 32.0) * 5.0 / 9.0 + 273.15,
            _ => v,
        };
        return match para {
            0 => k - 273.15,
            1 => (k - 273.15) * 9.0 / 5.0 + 32.0,
            _ => k,
        };
    }
    let us = CATEGORIAS[cat].unidades;
    v * us[de].fator / us[para].fator
}

// ---- leitura do que foi digitado

/// minúsculas, sem acentos e sem os complementos entre parênteses ("Galões (EUA)" → "galoes")
fn dobra(t: &str) -> String {
    const DE: &str = "áàâãäåéèêëíìîïóòôõöúùûüçñ";
    const PARA: &str = "aaaaaaeeeeiiiiooooouuuucn";
    let t = t.split('(').next().unwrap_or("").trim().to_lowercase();
    t.chars().map(|c| DE.chars().position(|d| d == c).and_then(|i| PARA.chars().nth(i)).unwrap_or(c)).collect()
}
/// a unidade digitada: (categoria, índice). Vale o símbolo, o nome no idioma da interface, em português e os apelidos
fn unidade(t: &str) -> Option<(usize, usize)> {
    let t = t.trim().trim_end_matches('.');
    if t.is_empty() {
        return None;
    }
    let procura = |casa: &dyn Fn(&Unidade) -> bool| CATEGORIAS.iter().enumerate().find_map(|(c, cat)| cat.unidades.iter().position(casa).map(|i| (c, i)));
    let d = dobra(t);
    // o símbolo exato primeiro ("K" é kelvin), depois sem diferenciar maiúsculas ("CM", "gb")
    procura(&|u| u.simbolo == t)
        .or_else(|| procura(&|u| dobra(u.simbolo).trim_end_matches('.') == d || dobra(&u.simbolo()).trim_end_matches('.') == d))
        .or_else(|| procura(&|u| u.apelidos.split('|').any(|a| a == d) || dobra(u.nome) == d || dobra(&idioma::tr(u.nome)) == d))
}
/// um número no começo da palavra: (valor, resto). A vírgula e o ponto valem como decimal; com os dois, o último é o
/// decimal; um só, seguido de exatamente 3 algarismos, é separador de milhar quando não é o decimal do idioma
fn numero(t: &str, virgula: bool) -> Option<(f64, &str)> {
    let fim = t.char_indices().find(|&(i, c)| !(c.is_ascii_digit() || c == '.' || c == ',' || (i == 0 && (c == '-' || c == '+')))).map_or(t.len(), |(i, _)| i);
    let (n, resto) = t.split_at(fim);
    if !n.contains(|c: char| c.is_ascii_digit()) {
        return None;
    }
    let local = if virgula { ',' } else { '.' };
    let ult = n.rfind(['.', ',']);
    let decimal = ult.filter(|&p| {
        let c = n[p..].chars().next().unwrap_or('.');
        if n.matches(c).count() > 1 {
            return false; // 1.000.000
        }
        let outro = if c == ',' { '.' } else { ',' };
        let inteiro = n[..p].trim_start_matches(['-', '+']);
        n.contains(outro) || c == local || n.len() - p - 1 != 3 || inteiro.is_empty() || inteiro.len() > 3 || inteiro == "0"
    });
    let limpo: String = n.char_indices().filter_map(|(i, c)| if Some(i) == decimal { Some('.') } else if c == '.' || c == ',' { None } else { Some(c) }).collect();
    limpo.parse::<f64>().ok().filter(|v| v.is_finite()).map(|v| (v, resto))
}
/// "5 ft 10 in", "1h 30min", "20°C" → (categoria, unidade da última parte, valor nela). Todas da mesma categoria
pub fn quantidade(t: &str) -> Option<(usize, usize, f64)> {
    quantidade_com(t, idioma::decimal_comma())
}
fn quantidade_com(t: &str, virgula: bool) -> Option<(usize, usize, f64)> {
    let mut partes: Vec<(f64, String)> = Vec::new();
    for p in t.split_whitespace() {
        match numero(p, virgula) {
            Some((v, resto)) => partes.push((v, resto.to_string())),
            None => {
                let (_, un) = partes.last_mut()?;
                if !un.is_empty() {
                    un.push(' ');
                }
                un.push_str(p);
            }
        }
    }
    // "1h30min": a palavra grudada é dividida só se, inteira, não for uma unidade ("m2", "km2")
    let mut i = 0;
    while i < partes.len() {
        if unidade(&partes[i].1).is_none() {
            let corte = partes[i].1.find(|c: char| c.is_ascii_digit()).filter(|&p| p > 0)?;
            let resto = partes[i].1.split_off(corte);
            let (v, un) = numero(&resto, virgula).map(|(v, r)| (v, r.trim_start().to_string()))?;
            partes.insert(i + 1, (v, un));
        }
        if i > 8 {
            return None;
        }
        i += 1;
    }
    let mut total: Option<(usize, usize, f64)> = None;
    for (v, un) in &partes {
        let (c, i) = unidade(un)?;
        total = Some(match total {
            None => (c, i, *v),
            // só somas do mesmo tipo, da maior para a menor, sem sinal
            Some((c0, i0, v0)) if c0 == c && c != TEMPERATURA && i0 != i && *v >= 0.0 && CATEGORIAS[c].unidades[i0].fator > CATEGORIAS[c].unidades[i].fator => {
                let conv = converte(c, i0, i, v0);
                (c, i, if v0 < 0.0 { conv - v } else { conv + v })
            }
            _ => return None,
        });
    }
    total
}

/// as palavras entre as duas unidades ("5 ft in cm", "5 pés para cm")
const LIGACOES: [&str; 22] = ["in", "to", "as", "into", "em", "para", "en", "a", "à", "=", "->", "→", "nach", "zu", "na", "do", "w", "в", "sang", "إلى", "から", "at"];

/// sem a unidade de destino: a que o Mac mostraria (métrico ↔ imperial). Só as unidades sem ambiguidade
fn destino_padrao(cat: usize, de: usize) -> Option<usize> {
    let pares: &[(usize, usize)] = match cat {
        // m→ft, km→mi, cm→in, mm→in, mi→km, yd→m, ft→m, in→cm, nmi→km
        COMPRIMENTO => &[(0, 6), (1, 4), (2, 7), (3, 7), (4, 1), (5, 0), (6, 0), (7, 2), (8, 1)],
        1 => &[(0, 4), (1, 5), (3, 4), (4, 0), (5, 1), (6, 0)],
        TEMPERATURA => &[(0, 1), (1, 0), (2, 0)],
        3 => &[(0, 3), (1, 6), (3, 0), (4, 0), (5, 1), (6, 1), (7, 1)],
        4 => &[(0, 4), (2, 3), (3, 2), (4, 0)],
        5 => &[(0, 2), (1, 0), (2, 0), (3, 0)],
        _ => &[],
    };
    pares.iter().find(|p| p.0 == de).map(|p| p.1)
}
/// "5 ft in cm" → "152,4 cm"; None = não é uma conversão
pub fn converte_frase(q: &str) -> Option<String> {
    converte_com(q, idioma::decimal_comma())
}
fn converte_com(q: &str, virgula: bool) -> Option<String> {
    if q.chars().count() > 80 || !q.contains(|c: char| c.is_ascii_digit()) {
        return None;
    }
    // pés e polegadas: 5'10"
    let q = q.replace(['\'', '′', '’'], " ft ").replace(['"', '″', '”'], " in ");
    let t: Vec<&str> = q.split_whitespace().collect();
    // "5 in in cm": cada palavra de ligação é testada, até as duas metades fazerem sentido
    for i in 1..t.len().saturating_sub(1) {
        if !LIGACOES.contains(&t[i].to_lowercase().as_str()) {
            continue;
        }
        if let (Some((c, de, v)), Some((c2, para))) = (quantidade_com(&t[..i].join(" "), virgula), unidade(&t[i + 1..].join(" "))) {
            return (c == c2).then(|| resultado(c, de, para, v, virgula)).flatten();
        }
    }
    let (c, de, v) = quantidade_com(&q, virgula)?;
    // uma letra só ("5 m", "7 g") pode ser o começo de outra busca: sem destino, não converte
    let un = t.last()?.trim_start_matches(|c: char| c.is_ascii_digit() || "+-.,".contains(c));
    if un.chars().count() < 2 {
        return None;
    }
    resultado(c, de, destino_padrao(c, de)?, v, virgula)
}
fn resultado(cat: usize, de: usize, para: usize, v: f64, virgula: bool) -> Option<String> {
    let r = converte(cat, de, para, v);
    // abaixo do zero absoluto não há temperatura
    if !r.is_finite() || (cat == TEMPERATURA && converte(cat, de, 2, v) < -1e-9) {
        return None;
    }
    let s = CATEGORIAS[cat].unidades[para].simbolo();
    Some(format!("{}{}{s}", formata(r, virgula), if s == "°" { "" } else { " " }))
}
/// até 7 algarismos significativos, sem zeros à direita (os inteiros saem inteiros)
fn formata(v: f64, virgula: bool) -> String {
    let m = v.abs();
    let t = if m == 0.0 {
        "0".to_string()
    } else if !(1e-6..1e15).contains(&m) {
        let t = format!("{v:.6e}");
        let (a, e) = t.split_once('e').unwrap_or((&t, "0"));
        let a = if a.contains('.') { a.trim_end_matches('0').trim_end_matches('.') } else { a };
        format!("{a}e{e}")
    } else {
        let casas = (6 - m.log10().floor() as i32).max(0) as usize;
        let t = format!("{v:.casas$}");
        if t.contains('.') { t.trim_end_matches('0').trim_end_matches('.').to_string() } else { t }
    };
    let t = if t == "-0" { "0".to_string() } else { t };
    if virgula { t.replace('.', ",") } else { t }
}

/// "timer 10 min", "10 minute timer", "timer 1h30", "temporizador 90 s" → segundos (até 24 h, como no Relógio)
pub fn timer_frase(q: &str) -> Option<u32> {
    let d = dobra(q);
    let nomes = [dobra(&idioma::tr("Timer")), dobra(&idioma::tr("Temporizador")), "timer".into(), "temporizador".into()];
    // a palavra "timer" em qualquer lugar da frase (nos idiomas sem espaços, grudada ao número)
    let nome = nomes.iter().find(|n| !n.is_empty() && d.contains(n.as_str()))?;
    let resto = d.replacen(nome.as_str(), " ", 1);
    const SOLTAS: [&str; 14] = ["set", "start", "a", "an", "for", "of", "de", "um", "iniciar", "por", "para", "pour", "un", "fur"];
    let resto = resto.split_whitespace().filter(|p| !SOLTAS.contains(p)).collect::<Vec<_>>().join(" ");
    // "10-minute": o traço depois do número separa; antes dele é sinal, e um timer negativo não existe
    let resto = match resto.find('-') {
        Some(p) if p > 0 => format!("{} {}", &resto[..p], &resto[p + 1..]),
        _ => resto,
    };
    if resto.is_empty() {
        return None;
    }
    let s = if let Ok(min) = resto.replace(',', ".").parse::<f64>() {
        min * 60.0 // só o número: minutos
    } else if let Some((m, s)) = resto.split_once(':') {
        // 1:30 = 1 min 30 s; 1:00:00 = 1 hora
        let (h, m, s) = match s.split_once(':') {
            Some((mm, ss)) => (m, mm, ss),
            None => ("0", m, s),
        };
        let n = |t: &str| t.parse::<u32>().ok().filter(|_| t.len() <= 3).map(f64::from);
        let seg = n(s).filter(|v| *v < 60.0)?;
        n(h)? * 3600.0 + n(m)? * 60.0 + seg
    } else {
        // "1h30" = 1 h 30 min
        let completa = if resto.ends_with(|c: char| c.is_ascii_digit()) { format!("{resto} min") } else { resto };
        let (c, i, v) = quantidade(&completa)?;
        if c != TEMPO {
            return None;
        }
        v * CATEGORIAS[TEMPO].unidades[i].fator
    };
    let s = s.round();
    (1.0..=86400.0).contains(&s).then_some(s as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn en(q: &str) -> Option<String> {
        converte_com(q, false)
    }
    fn ok(q: &str, r: &str) {
        assert_eq!(en(q).as_deref(), Some(r), "{q}");
    }

    #[test]
    fn converts_common_phrases() {
        ok("5 ft in cm", "152.4 cm");
        ok("5ft to cm", "152.4 cm");
        ok("5 in in cm", "12.7 cm");
        ok("1 mi in km", "1.609344 km");
        ok("2.5 kg to lb", "5.511557 lb");
        ok("100 km/h in mph", "62.13712 mph");
        ok("10 square feet in m2", "0.9290304 m²");
        ok("1 GB in mb", "1000 MB");
        ok("90 minutes to hours", "1.5 h");
        ok("12 fl oz to ml", "354.8824 mL");
        ok("3 cups to ml", "709.7647 mL");
        ok("180 ° to rad", "3.141593 rad");
    }
    #[test]
    fn temperature_uses_offsets() {
        ok("20 °C to °F", "68 °F");
        ok("-40 c in f", "-40 °F");
        ok("0 K in c", "-273.15 °C");
        ok("98.6f to c", "37 °C");
        assert_eq!(en("-1 K in c"), None);
        assert_eq!(en("-300 c in f"), None);
    }
    #[test]
    fn adds_compound_amounts() {
        ok("5 ft 10 in in cm", "177.8 cm");
        ok("5'10\" in cm", "177.8 cm");
        ok("1h30min to s", "5400 s");
        assert_eq!(en("5 ft 3 kg in cm"), None);
        assert_eq!(en("10 in 5 ft in cm"), None);
    }
    #[test]
    fn default_target_needs_an_unambiguous_unit() {
        ok("100 km", "62.13712 mi");
        ok("20 °C", "68 °F");
        ok("5'10\"", "177.8 cm");
        for q in ["5 m", "7 g", "10 min", "4 gb", "2024", "word 5 ft", "windows 11", "ft", "", "mp3 to wav", "7 in"] {
            assert!(q == "7 in" || en(q).is_none(), "{q}");
        }
    }
    #[test]
    fn rejects_what_is_not_a_conversion() {
        for q in ["5 ft in kg", "5 ft in", "in cm", "5 in cm", "5 bananas in cm", "how many cm in 5 ft", "5+3", "1 usd in eur", "7 to 9"] {
            assert_eq!(en(q), None, "{q}");
        }
    }
    #[test]
    fn numbers_follow_either_decimal_mark() {
        assert_eq!(numero("1,5", false), Some((1.5, "")));
        assert_eq!(numero("1,500", false), Some((1500.0, "")));
        assert_eq!(numero("1,500", true), Some((1.5, "")));
        assert_eq!(numero("1.500", true), Some((1500.0, "")));
        assert_eq!(numero("0,125", false), Some((0.125, "")));
        assert_eq!(numero("1.234,5", false), Some((1234.5, "")));
        assert_eq!(numero("1.000.000km", false), Some((1e6, "km")));
        assert_eq!(numero(".5", false), Some((0.5, "")));
        assert_eq!(numero("-", false), None);
        assert_eq!(numero("1-2", false), Some((1.0, "-2")));
        assert_eq!(converte_com("2,5 m em cm", true).as_deref(), Some("250 cm"));
        assert_eq!(converte_com("1 pé para cm", true).as_deref(), Some("30,48 cm"));
    }
    #[test]
    fn formats_extremes() {
        assert_eq!(formata(0.0, false), "0");
        assert_eq!(formata(-1e-20, false), "-1e-20");
        assert_eq!(formata(123456789.0, false), "123456789");
        assert_eq!(formata(1.5e18, true), "1,5e18");
        assert_eq!(formata(999999.95, false), "999999.9");
        assert_eq!(formata(100.0, false), "100");
    }
    #[test]
    fn reads_timers() {
        let t = timer_frase;
        assert_eq!(t("timer 10 min"), Some(600));
        assert_eq!(t("10 minute timer"), Some(600));
        assert_eq!(t("10-minute timer"), Some(600));
        assert_eq!(t("Set a timer for 5 minutes"), Some(300));
        assert_eq!(t("timer 25"), Some(1500));
        assert_eq!(t("timer 90s"), Some(90));
        assert_eq!(t("timer 1h30"), Some(5400));
        assert_eq!(t("timer 1 h 30 min"), Some(5400));
        assert_eq!(t("timer 1:30"), Some(90));
        assert_eq!(t("timer 1:00:00"), Some(3600));
        assert_eq!(t("temporizador 2 minutos"), Some(120));
        for q in ["timer", "timer app", "timer 0", "timer 25 h", "timer 5 km", "10 min", "timer -5", "timer 1:75", "timer nan", "timer inf"] {
            assert_eq!(t(q), None, "{q}");
        }
    }
    #[test]
    fn every_alias_finds_its_own_unit() {
        // um apelido repetido noutra unidade levaria à conta errada em silêncio
        for (c, cat) in CATEGORIAS.iter().enumerate() {
            for (i, un) in cat.unidades.iter().enumerate() {
                assert_eq!(unidade(un.simbolo), Some((c, i)), "{}", un.simbolo);
                assert_eq!(unidade(un.nome), Some((c, i)), "{}", un.nome);
                for a in un.apelidos.split('|').filter(|a| !a.is_empty()) {
                    assert_eq!(unidade(a), Some((c, i)), "{a}");
                }
            }
        }
    }
}
