//! Os sinais do WIN juntos: um relogio so', os fechamentos de 1 min, o preparo da manha e o resumo do dia que o preparo dos
//! proximos pregoes usa.

use crate::ciclo::MINUTOS;
use crate::json::J;
use crate::obj;
use crate::relogio::{inicio_do_dia, segundo_do_dia, Relogio};
use crate::slots::{Calculo, Dia};
use crate::tipos::{Dono, Lado, Ms, Negocio, TT_LEILAO};

const ABRE_S: i64 = 9 * 3600;
const FECHA_S: i64 = 17 * 3600 + 30 * 60;

/// O que os sinais precisam saber antes de o pregao abrir.
#[derive(Clone, Debug)]
pub struct Preparo {
    /// a mediana das amplitudes dos 20 pregoes anteriores
    pub u: f64,
    /// os fechamentos de 1 min dos 2 pregoes anteriores, em sequencia
    pub fechamentos: Vec<f64>,
    /// hoje o WIN troca de contrato
    pub troca: bool,
}

impl Default for Preparo {
    fn default() -> Preparo {
        Preparo { u: f64::NAN, fechamentos: Vec::new(), troca: false }
    }
}

impl Preparo {
    pub fn pronto(&self) -> bool {
        self.u.is_finite() && self.u > 0.0 && self.fechamentos.len() == 2 * MINUTOS
            && self.fechamentos.iter().all(|x| x.is_finite())
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sinal {
    pub dono: Dono,
    /// a hora de entrada do estudo (a decisao + a latencia que ele supoe)
    pub ms: Ms,
    pub lado: Lado,
    /// quanto a operacao pode durar; 0 = sem prazo
    pub prazo: Ms,
    /// o relogio no negocio que decidiu
    pub decisao: Ms,
}

/// O horario que os estudos contam.
pub fn no_horario(ms: Ms) -> bool {
    (ABRE_S..FECHA_S).contains(&segundo_do_dia(ms))
}

/// A latencia que o estudo supoe entre a decisao e a entrada: 60 ms ate' as 09:05, 40 ms depois.
pub fn com_latencia(ms: Ms) -> Ms {
    ms + if (32_400..32_700).contains(&segundo_do_dia(ms)) { 60 } else { 40 }
}

pub struct Sinais {
    preparo: Preparo,
    pronto: bool,
    zero: Ms,
    relogio: Relogio,
    resolvidos: Vec<Negocio>,
    /// os fechamentos de 1 min pela hora do relogio (os sinais) e pela que a bolsa gravou (o resumo do dia)
    fechou: [f64; MINUTOS],
    gravou: [f64; MINUTOS],
    extremos: Option<(f64, f64)>,
    calculos: Vec<(Dono, Box<dyn Calculo>)>,
}

impl Sinais {
    pub fn novo(ms_do_dia: Ms, preparo: Preparo) -> Sinais {
        let zero = inicio_do_dia(ms_do_dia);
        let calculos = Dono::SINAIS.iter().filter_map(|d| Some((*d, (d.ficha()?.novo)(zero)))).collect();
        Sinais { pronto: preparo.pronto(), preparo, zero, relogio: Relogio::default(), resolvidos: Vec::with_capacity(8), fechou: [f64::NAN; MINUTOS],
                 gravou: [f64::NAN; MINUTOS], extremos: None, calculos }
    }

    /// O preparo que terminou depois do 1o negocio do dia.
    pub fn preparar(&mut self, p: Preparo) {
        self.pronto = p.pronto();
        self.preparo = p;
    }

    pub fn relogio(&self) -> Ms {
        self.relogio.agora().unwrap_or(0)
    }
    /// Faltou um pedaco da fita de hoje?
    pub fn faltou(&self) -> bool {
        self.relogio.faltou()
    }

    /// Um negocio do WIN; os sinais que nasceram nele vao a `out`.
    pub fn negocio(&mut self, n: &Negocio, out: &mut Vec<Sinal>) {
        let s = segundo_do_dia(n.ms);
        if n.tipo != TT_LEILAO && (ABRE_S..FECHA_S).contains(&s) {
            self.gravou[((s - ABRE_S) / 60) as usize] = n.preco;
            self.extremos = Some(self.extremos.map_or((n.preco, n.preco), |(a, b)| (a.max(n.preco), b.min(n.preco))));
        }
        for (_, c) in &mut self.calculos {
            c.cru(n);
        }
        self.relogio.chegar(n, &mut self.resolvidos);
        for n in &self.resolvidos {
            if n.tipo == TT_LEILAO {
                continue;
            }
            let s = segundo_do_dia(n.ms);
            if (ABRE_S..FECHA_S).contains(&s) {
                self.fechou[((s - ABRE_S) / 60) as usize] = n.preco;
            }
            for (dono, c) in &mut self.calculos {
                if !self.preparo.troca || dono.ficha().is_some_and(|f| f.na_troca) {
                    c.negocio(n, &Dia { dono: *dono, zero: self.zero, preparo: &self.preparo, pronto: self.pronto, fechou: &self.fechou }, out);
                }
            }
        }
    }

    /// O resumo do dia, para o preparo dos proximos pregoes. `None` = nenhum negocio no horario.
    pub fn resumo(&self) -> Option<Resumo> {
        let (max, min) = self.extremos?;
        Some(Resumo { amplitude: max - min, fechamentos: self.gravou.to_vec() })
    }
}

/// O que fica de um pregao. Os antigos so' tem a amplitude.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Resumo {
    pub amplitude: f64,
    /// por minuto, de 09:00 a 17:29; `NaN` = sem negocio
    pub fechamentos: Vec<f64>,
}

impl Resumo {
    pub fn em_json(&self) -> J {
        let f = self.fechamentos.iter().map(|x| if x.is_finite() { J::Num(*x) } else { J::Nulo }).collect::<Vec<_>>();
        obj! {"amplitude" => self.amplitude, "fechamentos" => f}
    }
    pub fn de_json(j: &J) -> Option<Resumo> {
        Some(Resumo { amplitude: j.get("amplitude").num().filter(|x| *x > 0.0)?,
                      fechamentos: j.get("fechamentos").lista().iter().map(|x| x.num().unwrap_or(f64::NAN)).collect() })
    }
}

/// O preparo do dia a partir dos resumos dos pregoes anteriores, do mais antigo ao ultimo.
pub fn preparar(antes: &[Resumo], troca: bool) -> Result<Preparo, String> {
    let mut a: Vec<f64> = antes.iter().rev().take(20).map(|r| r.amplitude).collect();
    if a.len() < 10 {
        return Err(format!("so' {} pregoes anteriores: a unidade do dia pede 10", a.len()));
    }
    a.sort_by(f64::total_cmp);
    let k = a.len() / 2;
    let u = if a.len() % 2 == 1 { a[k] } else { (a[k - 1] + a[k]) / 2.0 };
    let com: Vec<&Resumo> = antes[antes.len() - 3.min(antes.len())..].iter().filter(|r| r.fechamentos.len() == MINUTOS).collect();
    if com.len() < 2 || com.len() < antes.len().min(3) {
        return Err("faltam os fechamentos dos ultimos pregoes".into());
    }
    let mut ult = f64::NAN;
    let mut fechamentos = Vec::with_capacity(3 * MINUTOS);
    for v in com.iter().flat_map(|r| &r.fechamentos) {
        ult = if v.is_finite() { *v } else { ult };
        fechamentos.push(ult);
    }
    fechamentos.drain(..fechamentos.len() - 2 * MINUTOS);
    Ok(Preparo { u, fechamentos, troca })
}

#[cfg(test)]
mod testes {
    use super::*;

    fn resumo(amplitude: f64, preco: f64) -> Resumo {
        let mut f = vec![f64::NAN; MINUTOS];
        f[3] = preco;
        Resumo { amplitude, fechamentos: f }
    }

    #[test]
    fn o_preparo_sai_dos_ultimos_pregoes() {
        let mut v: Vec<Resumo> = (0..25).map(|k| Resumo { amplitude: 100.0 * k as f64, ..Default::default() }).collect();
        assert!(preparar(&v[..9], false).is_err() && preparar(&v, false).is_err());
        v.extend((0..5).map(|k| resumo(5000.0 + k as f64, 10.0 + k as f64)));
        let p = preparar(&v, true).unwrap();
        // os 20 ultimos: 1000 a 2400 e os 5 novos
        assert_eq!(p.u, (1900.0 + 2000.0) / 2.0);
        assert!(p.pronto() && p.troca);
        assert_eq!((p.fechamentos[0], p.fechamentos[3], p.fechamentos[MINUTOS + 2], p.fechamentos[MINUTOS + 3]), (12.0, 13.0, 13.0, 14.0));
    }

    #[test]
    fn o_resumo_vai_e_volta_do_disco() {
        let r = resumo(2050.0, 166_500.0);
        let v = Resumo::de_json(&J::ler(&r.em_json().to_string()).unwrap()).unwrap();
        assert_eq!((v.amplitude, v.fechamentos[3], v.fechamentos.len()), (r.amplitude, 166_500.0, MINUTOS));
        assert!(v.fechamentos[4].is_nan());
    }

    const ZERO: Ms = 1_797_217_200_000; // 14/12/2026 00:00
    const DEZ: Ms = ZERO + 10 * 3_600_000;
    const PROVAS: [i64; 2] = [crate::slots::prova1::MARCA, crate::slots::prova2a05::MARCA];

    fn pronto(troca: bool) -> Preparo {
        Preparo { u: 3000.0, fechamentos: vec![166_000.0; 2 * MINUTOS], troca }
    }
    /// Quem pediu entrada nos dois negocios marcados, um segundo depois do outro.
    fn pedem(s: &mut Sinais, ms: Ms) -> Vec<Sinal> {
        let mut out = vec![];
        for (k, qtd) in PROVAS.into_iter().enumerate() {
            s.negocio(&Negocio { ms: ms + 1000 * k as i64, preco: 166_500.0, qtd, tipo: 2 + k as i32, ..Default::default() }, &mut out);
        }
        out
    }

    #[test]
    fn o_pedido_sai_com_o_dono_o_lado_e_a_latencia() {
        let [a, b] = Dono::SINAIS;
        let v = pedem(&mut Sinais::novo(DEZ, pronto(false)), DEZ);
        assert_eq!(v, [Sinal { dono: a, ms: DEZ + 41, lado: Lado::Compra, prazo: 0, decisao: DEZ },
                       Sinal { dono: b, ms: DEZ + 1041, lado: Lado::Venda, prazo: 0, decisao: DEZ + 1000 }]);
    }

    #[test]
    fn no_dia_da_troca_de_contrato_so_opera_quem_pode() {
        let v = pedem(&mut Sinais::novo(DEZ, pronto(true)), DEZ);
        assert_eq!(v.iter().map(|x| x.dono).collect::<Vec<_>>(), [Dono::SINAIS[0]]);
    }

    #[test]
    fn sem_o_preparo_ninguem_pede_ate_ele_chegar() {
        let mut s = Sinais::novo(DEZ, Preparo::default());
        assert!(pedem(&mut s, DEZ).is_empty());
        s.preparar(pronto(false));
        assert_eq!(pedem(&mut s, DEZ + 10_000).len(), 2);
    }
}
