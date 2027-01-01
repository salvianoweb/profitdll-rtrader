//! Quanto se pode arriscar em cada modalidade, o dia do payroll e o contrato vigente. A estacao e as contas dela: `estacoes`.

use crate::ajustes::{Ajustes, CAPITAL_REAL, CAPITAL_SIMULADOR, CAPITAL_SWING};
use crate::json::J;
use crate::tipos::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Modalidade {
    Real,
    Simulador,
    Swing,
}

impl Modalidade {
    pub fn de(nome: &str) -> Option<Modalidade> {
        match nome.to_lowercase().as_str() {
            "real" | "daytrade" | "day trade" => Some(Modalidade::Real),
            "simulador" | "sim" => Some(Modalidade::Simulador),
            "swing" | "swingtrade" => Some(Modalidade::Swing),
            _ => None,
        }
    }
    pub fn nome(self) -> &'static str {
        ["real", "simulador", "swing"][self as usize]
    }
    pub fn dinheiro(self) -> bool {
        self != Modalidade::Simulador
    }

    /// O capital, a margem de cada contrato e os tetos. A swing nao tem margem de day trade: a corretora confere.
    pub fn ajustes(self) -> Ajustes {
        let a = Ajustes::default();
        match self {
            Modalidade::Real => Ajustes { capital_alocado: CAPITAL_REAL, ..a },
            Modalidade::Simulador => Ajustes { capital_alocado: CAPITAL_SIMULADOR, limite_contratos_individual: 100,
                                               limite_contratos_total: 100, ..a },
            Modalidade::Swing => Ajustes { capital_alocado: CAPITAL_SWING, limite_contratos_individual: 100,
                                           limite_contratos_total: 100, margem_contrato: [0.0; N_ATIVOS],
                                           teto_contratos: [0; N_ATIVOS], perda_max_semana: 10_000.0, perda_max_mes: 20_000.0, ..a },
        }
    }
}

/// O numero da corretora na fita da bolsa, para medir o atraso das nossas ordens: ponha o da sua.
pub const AGENTE: i32 = 0;

/// No dia do payroll dos EUA a conta de subida e' o simulador. `calendario` = o `payroll_calendario.json`.
pub fn payroll(calendario: &J, hoje: i64) -> bool {
    let data = format!("{:04}-{:02}-{:02}", hoje / 10_000, hoje / 100 % 100, hoje % 100);
    calendario.get("datas_payroll").lista().iter().any(|d| d.texto() == data)
}

/// O calendario nao tem as datas do ano de `hoje`: ele nao diz se hoje e' dia de payroll.
pub fn sem_o_ano(calendario: &J, hoje: i64) -> bool {
    let ano = format!("{}-", hoje / 10_000);
    !calendario.get("datas_payroll").lista().iter().any(|d| d.texto().starts_with(&ano))
}

/// Os eventos da agenda economica do dia: (segundo do dia, estrelas). `cal` = o arquivo que o calendario grava.
pub fn agenda(cal: &J) -> Vec<(i64, i64)> {
    cal.get("eventos").lista().iter().filter_map(|e| Some((crate::relogio::hora(e.get("hora").texto())?, e.get("importancia").int()?))).collect()
}

// ------------------------------------------------------------------------------------------------ os contratos
const LETRAS: [&str; 12] = ["F", "G", "H", "J", "K", "M", "N", "Q", "U", "V", "X", "Z"];

/// Os contratos que podem ser o vigente em `hoje` (AAAAMMDD), do mais proximo ao mais longe.
pub fn candidatos(a: Ativo, hoje: i64) -> Vec<String> {
    let (ano, mes) = (hoje / 10_000, hoje / 100 % 100);
    (0..5).map(|k| (ano + (mes - 1 + k) / 12, (mes - 1 + k) % 12 + 1))
        .filter(|(_, m)| a != Ativo::Win || m % 2 == 0)
        .map(|(ano, m)| format!("{}{}{:02}", a.nome(), LETRAS[m as usize - 1], ano % 100))
        .collect()
}

/// Dos contratos (ticker, vencimento), o vigente: o que vence primeiro. No dia do vencimento ja' se opera o seguinte, para onde o
/// mercado foi; na vespera, nao. So' o WDO, que negocia ate' o fim do dia, fica no que vence se nao se souber qual e' o seguinte.
/// O bool = hoje e' dia de troca.
pub fn vigente(a: Ativo, contratos: &[(String, i64)], hoje: i64) -> Option<(String, bool)> {
    let mut v: Vec<&(String, i64)> = contratos.iter().filter(|c| c.1 >= hoje && c.0.starts_with(a.nome())).collect();
    v.sort_by_key(|c| c.1);
    let troca = v.first()?.1 == hoje && (a != Ativo::Wdo || v.len() > 1);
    v.get(usize::from(troca)).map(|c| (c.0.clone(), troca))
}

/// O que a linha `CONTRATO` do registro diz do vencimento.
pub fn da_troca(troca: bool, vence: i64, hoje: i64) -> &'static str {
    match (troca, vence == hoje) {
        (true, _) => " (dia de troca)",
        (_, true) => " *** vence hoje, e nao se sabe qual e' o seguinte: o mercado ja' pode estar nele ***",
        _ => "",
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn o_contrato_vigente() {
        assert_eq!(candidatos(Ativo::Win, 20261222), ["WINZ26", "WING27", "WINJ27"]);
        assert_eq!(candidatos(Ativo::Wdo, 20261222)[..3], ["WDOZ26", "WDOF27", "WDOG27"]);
        let c = [("BITF27".to_string(), 20270129), ("BITX26".to_string(), 20261127), ("BITZ26".to_string(), 20261223)];
        assert_eq!(vigente(Ativo::Bit, &c, 20261222), Some(("BITZ26".into(), false)));
        assert_eq!(vigente(Ativo::Bit, &c, 20261223), Some(("BITF27".into(), true)));
        assert_eq!(vigente(Ativo::Win, &c, 20261222), None, "de outro ativo nao serve");
    }

    /// 31/08, 30/09, 30/10, 30/11 e 30/12/2026: no dia do vencimento o seguinte teve de 10 a 14 vezes os negocios do que vencia; na
    /// vespera, o contrario. Em 28/08/2026 o motor antigo trocou na vespera, e leu posicao zero com a conta posicionada.
    #[test]
    fn o_dolar_troca_no_dia_do_vencimento_e_nao_na_vespera() {
        let c = [("WDOG27".to_string(), 20270129), ("WDOF27".to_string(), 20261230), ("WDOH27".to_string(), 20270226)];
        assert_eq!(vigente(Ativo::Wdo, &c, 20261229), Some(("WDOF27".into(), false)), "a vespera ainda e' do que vence");
        assert_eq!(vigente(Ativo::Wdo, &c, 20261230), Some(("WDOG27".into(), true)), "no dia, o seguinte");
        assert_eq!(vigente(Ativo::Wdo, &c, 20270104), Some(("WDOG27".into(), false)));
        let agosto = [("WDOU26".to_string(), 20260831), ("WDOV26".to_string(), 20260930)];
        assert_eq!(vigente(Ativo::Wdo, &agosto, 20260828), Some(("WDOU26".into(), false)), "sexta, com o vencimento na segunda");
        assert_eq!(vigente(Ativo::Wdo, &agosto, 20260831), Some(("WDOV26".into(), true)));
    }

    /// Sem saber qual e' o seguinte, o WDO fica no que vence, que negocia ate' o fim, e o registro diz. O WIN e o BIT param cedo: nao sobem.
    #[test]
    fn sem_o_seguinte_so_o_dolar_fica_no_que_vence() {
        let so = |t: &str| [(t.to_string(), 20261230)];
        assert_eq!(vigente(Ativo::Wdo, &so("WDOF27"), 20261230), Some(("WDOF27".into(), false)));
        assert_eq!(vigente(Ativo::Win, &so("WINZ26"), 20261230), None);
        assert_eq!(vigente(Ativo::Bit, &so("BITZ26"), 20261230), None);
        assert_eq!(da_troca(true, 20270129, 20261230), " (dia de troca)");
        assert!(da_troca(false, 20261230, 20261230).contains("vence hoje"));
        assert_eq!(da_troca(false, 20270129, 20261230), "");
    }

    #[test]
    fn o_payroll_e_os_limites() {
        let c = J::ler(r#"{"datas_payroll": ["2026-12-04", "2027-01-08"]}"#).unwrap();
        assert!(payroll(&c, 20270108) && !payroll(&c, 20261222) && !payroll(&J::Nulo, 20270108));
        assert!(!sem_o_ano(&c, 20270104) && sem_o_ano(&c, 20280103) && sem_o_ano(&J::Nulo, 20270108), "sem as datas, quem opera tem de saber");
        let a = J::ler(r#"{"eventos": [{"hora": "10:30", "importancia": 3}, {"hora": "", "importancia": 2}, {"hora": "15:00", "importancia": 1}]}"#).unwrap();
        assert_eq!((agenda(&a), agenda(&J::Nulo)), (vec![(37_800, 3), (54_000, 1)], vec![]));
        let r = Modalidade::Real.ajustes();
        assert_eq!((r.nivel_perda(), r.nivel_meta(), r.limite_contratos_total), (Some(-200.0), Some(250.0), 10));
        assert_eq!(Modalidade::Simulador.ajustes().nivel_perda(), Some(-2000.0));
    }
}
