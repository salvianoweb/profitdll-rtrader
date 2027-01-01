//! Os resumos dos pregoes anteriores, num arquivo de texto: uma linha por pregao, do mais antigo ao ultimo.

use crate::json::J;
use crate::relogio::{aaaammdd, dia_de_aaaammdd};
use crate::sinais::{preparar, Preparo, Resumo};
use std::collections::BTreeMap;
use std::path::Path;

/// Quantos pregoes ficam.
const GUARDA: usize = 40;

#[derive(Default)]
pub struct Historia(BTreeMap<i64, Resumo>);

impl Historia {
    /// Arquivo que nao existe = historia vazia; linha estragada fica de fora.
    pub fn ler(caminho: &Path) -> Historia {
        let texto = std::fs::read_to_string(caminho).unwrap_or_default();
        Historia(texto.lines().filter_map(|l| {
            let j = J::ler(l).ok()?;
            Some((dia_de_aaaammdd(j.get("dia").int()?), Resumo::de_json(&j)?))
        }).collect())
    }

    pub fn gravar(&self, caminho: &Path) -> std::io::Result<()> {
        let mut texto = String::new();
        for (dia, r) in self.0.iter().skip(self.0.len().saturating_sub(GUARDA)) {
            let J::Obj(mut v) = r.em_json() else { continue };
            v.insert(0, ("dia".into(), J::from(aaaammdd(*dia))));
            texto += &format!("{}\n", J::Obj(v));
        }
        let novo = caminho.with_extension("novo");
        std::fs::write(&novo, texto)?;
        std::fs::rename(novo, caminho)
    }

    pub fn por(&mut self, dia: i64, r: Resumo) {
        self.0.insert(dia, r);
    }

    /// O pregao `dia` refeito a partir da base. `false` = falta nela algum minuto do que ja' estava aqui: fica o que estava.
    pub fn refazer(&mut self, dia: i64, r: Resumo) -> bool {
        let tem = |m: usize| r.fechamentos.get(m).is_some_and(|x| x.is_finite());
        let falta = self.0.get(&dia).is_some_and(|v| v.fechamentos.iter().enumerate().any(|(m, x)| x.is_finite() && !tem(m)));
        if !falta {
            self.por(dia, r);
        }
        !falta
    }

    pub fn ultimo(&self) -> Option<i64> {
        self.0.keys().next_back().copied()
    }

    /// O ultimo pregao antes de `dia`.
    pub fn ultimo_antes(&self, dia: i64) -> Option<i64> {
        self.0.range(..dia).next_back().map(|x| *x.0)
    }

    /// O preparo do pregao `dia`, so' com o que veio antes dele.
    pub fn preparo(&self, dia: i64, troca: bool) -> Result<Preparo, String> {
        preparar(&self.0.range(..dia).map(|x| x.1.clone()).collect::<Vec<_>>(), troca)
    }
}

/// O dia em que a serie continua do WIN muda de contrato: a quarta-feira mais perta do dia 15 dos meses pares.
pub fn dia_de_troca(dia: i64) -> bool {
    let d = aaaammdd(dia);
    (d / 100 % 2) == 0 && (dia + 3).rem_euclid(7) == 2 && (12..=18).contains(&(d % 100))
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn as_trocas_de_2026() {
        let v: Vec<i64> = (0..365).map(|k| dia_de_aaaammdd(20260101) + k).filter(|d| dia_de_troca(*d)).map(aaaammdd).collect();
        assert_eq!(v, [20260218, 20260415, 20260617, 20260812, 20261014, 20261216]);
    }

    #[test]
    fn a_base_cortada_nao_troca_o_pregao_que_o_motor_viu_inteiro() {
        let dia = dia_de_aaaammdd(20261223);
        let ate = |fim: usize, amplitude: f64| Resumo { amplitude, fechamentos: (0..510).map(|m| if m < fim { 166_000.0 } else { f64::NAN }).collect() };
        let mut h = Historia::default();
        assert!(h.refazer(dia, ate(360, 1500.0)), "o dia que o motor nao viu entra como a base o tem");
        assert!(h.refazer(dia, ate(510, 2000.0)));
        assert!(!h.refazer(dia, ate(360, 1700.0)), "o download parou as 15:00");
        assert_eq!(h.0[&dia].amplitude, 2000.0);
        assert!(h.refazer(dia, ate(510, 1995.0)), "a base inteira e' que vale: foi nela que o sinal foi medido");
        assert_eq!(h.0[&dia].amplitude, 1995.0);
    }

    #[test]
    fn o_arquivo_guarda_os_ultimos_e_volta_igual() {
        let mut h = Historia::default();
        for k in 0..50 {
            h.por(dia_de_aaaammdd(20260701) + k, Resumo { amplitude: 1000.0 + k as f64, fechamentos: vec![1.0; 510] });
        }
        let f = std::env::temp_dir().join(format!("rtrader_historia_{}", std::process::id()));
        h.gravar(&f).unwrap();
        let v = Historia::ler(&f);
        std::fs::remove_file(&f).unwrap();
        assert_eq!((v.0.len(), v.ultimo()), (GUARDA, h.ultimo()));
        let dia = dia_de_aaaammdd(20260701) + 49;
        assert_eq!(v.0[&dia], h.0[&dia]);
        assert_eq!(v.preparo(dia, false).unwrap().u, 1038.5, "o proprio dia nao entra");
    }
}
