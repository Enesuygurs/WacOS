//! Avisos de bateria nos níveis escolhidos pelo usuário (Ajustes > Energia): até dois de bateria fraca e um de bateria
//! carregada. Sem timer: o Windows avisa a janela principal quando a carga ou a tomada muda (WM_POWERBROADCAST).
//! bateria_aviso1, bateria_aviso2 e bateria_cheia = a porcentagem; 0 (o padrão) = desligado.
use std::sync::Mutex;

use comum::idioma::tr;
use comum::windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};

use crate::{atualizacao, shell};

#[derive(Clone, Copy, Debug, PartialEq)]
struct Carga {
    pct: i32,
    tomada: bool,
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum Aviso {
    Fraca,
    Cheia,
}
static ANTES: Mutex<Option<Carga>> = Mutex::new(None);

/// só avisa quando o nível é atravessado (ou a tomada sai já abaixo dele): nunca se repete no mesmo nível
fn decide(antes: Option<Carga>, agora: Carga, fracos: [i32; 2], cheia: i32) -> Option<Aviso> {
    let antes = antes?;
    if !agora.tomada && fracos.iter().any(|&n| n > 0 && agora.pct <= n && (antes.pct > n || antes.tomada)) {
        return Some(Aviso::Fraca);
    }
    (agora.tomada && cheia > 0 && agora.pct >= cheia && antes.pct < cheia).then_some(Aviso::Cheia)
}
/// na partida e a cada mudança de energia
pub fn conferir() {
    if shell::foto() {
        return;
    }
    let mut ps = SYSTEM_POWER_STATUS::default();
    // 128 = sem bateria; 255 = não sabe
    if unsafe { GetSystemPowerStatus(&mut ps) }.is_err() || ps.BatteryFlag & 128 != 0 || ps.BatteryLifePercent > 100 {
        return;
    }
    let agora = Carga { pct: ps.BatteryLifePercent as i32, tomada: ps.ACLineStatus == 1 };
    let antes = match ANTES.lock() {
        Ok(mut a) => a.replace(agora),
        Err(_) => return,
    };
    let n = |k: &str| shell::setting(k, "0").trim().parse::<i32>().unwrap_or(0).clamp(0, 100);
    let Some(a) = decide(antes, agora, [n("bateria_aviso1"), n("bateria_aviso2")], n("bateria_cheia")) else { return };
    let (titulo, corpo) = match a {
        Aviso::Fraca => (tr("Bateria Fraca"), tr("Conecte o carregador em breve.")),
        Aviso::Cheia => (tr("Bateria Carregada"), tr("Você já pode desconectar o carregador.")),
    };
    // a notificação espera o serviço do Windows: fora da thread da interface
    std::thread::spawn(move || atualizacao::avisar(&format!("{titulo} ({}%)", agora.pct), &corpo));
}

#[cfg(test)]
mod tests {
    use super::*;
    fn c(pct: i32, tomada: bool) -> Carga {
        Carga { pct, tomada }
    }
    #[test]
    fn warns_once_per_crossed_level() {
        let f = [30, 10];
        assert_eq!(decide(Some(c(31, false)), c(30, false), f, 0), Some(Aviso::Fraca));
        assert_eq!(decide(Some(c(30, false)), c(29, false), f, 0), None);
        assert_eq!(decide(Some(c(11, false)), c(10, false), f, 0), Some(Aviso::Fraca));
        // acordou do repouso bem abaixo: um aviso só
        assert_eq!(decide(Some(c(60, false)), c(5, false), f, 0), Some(Aviso::Fraca));
        // tirou da tomada já abaixo do nível
        assert_eq!(decide(Some(c(20, true)), c(20, false), f, 0), Some(Aviso::Fraca));
        assert_eq!(decide(Some(c(31, true)), c(30, true), f, 0), None);
    }
    #[test]
    fn full_only_while_plugged_in() {
        assert_eq!(decide(Some(c(79, true)), c(80, true), [0, 0], 80), Some(Aviso::Cheia));
        assert_eq!(decide(Some(c(80, true)), c(81, true), [0, 0], 80), None);
        assert_eq!(decide(Some(c(79, false)), c(80, false), [0, 0], 80), None);
    }
    #[test]
    fn silent_when_off_or_at_start() {
        assert_eq!(decide(Some(c(50, false)), c(1, false), [0, 0], 0), None);
        assert_eq!(decide(None, c(5, false), [30, 10], 80), None);
    }
}
