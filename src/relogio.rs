//! O tempo do motor. A bolsa manda a hora de cada negocio, e um negocio atrasado pode chegar com hora de antes: o
//! `Relogio` so' anda para a frente, e um salto de mais de 60 s so' vale com 5 negocios confirmando. E' o relogio com
//! que os sinais sao medidos nos estudos; qualquer mudanca aqui muda o sinal.

use crate::sinais::no_horario;
use crate::tipos::{Ms, Negocio, TT_LEILAO};
use std::collections::VecDeque;

const BRASILIA_MS: i64 = 3 * 3_600_000;
const DIA_MS: i64 = 86_400_000;
const SALTO_MS: i64 = 60_000;
const CONFIRMAM: usize = 5;
/// No meio do pregao so' um leilao para a fita por tanto tempo: sem ele, os negocios do meio nao vieram.
const FALTOU_MS: i64 = 120_000;

/// O segundo do dia, na hora de Brasilia.
#[inline]
pub fn segundo_do_dia(ms: Ms) -> i64 {
    (ms - BRASILIA_MS).div_euclid(1000).rem_euclid(86_400)
}

/// O dia de Brasilia (dias desde 1970) e o ms em que ele comeca.
#[inline]
pub fn dia_de(ms: Ms) -> i64 {
    (ms - BRASILIA_MS).div_euclid(DIA_MS)
}
#[inline]
pub fn inicio_do_dia(ms: Ms) -> Ms {
    dia_de(ms) * DIA_MS + BRASILIA_MS
}

/// AAAAMMDD de um dia contado desde 1970 (calendario civil).
pub fn aaaammdd(dia: i64) -> i64 {
    let z = dia + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    (yoe + era * 400 + i64::from(m <= 2)) * 10_000 + m * 100 + d
}

pub fn dia_de_aaaammdd(x: i64) -> i64 {
    let (m, d) = (x / 100 % 100, x % 100);
    let a = x / 10_000 - i64::from(m <= 2);
    let era = a.div_euclid(400);
    let yoe = a - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

/// "HH:MM:SS.mmm" de Brasilia.
pub fn hms(ms: Ms) -> String {
    let s = segundo_do_dia(ms);
    format!("{:02}:{:02}:{:02}.{:03}", s / 3600, s / 60 % 60, s % 60, ms.rem_euclid(1000))
}

#[derive(Clone, Default)]
pub struct Relogio {
    agora: Option<Ms>,
    /// os negocios adiantados, esperando confirmacao
    bloco: Vec<Negocio>,
    fila: VecDeque<Negocio>,
    soltos: Vec<Negocio>,
    /// faltou um pedaco da fita, no horario que os sinais contam
    faltou: bool,
}

impl Relogio {
    pub fn agora(&self) -> Option<Ms> {
        self.agora
    }
    pub fn faltou(&self) -> bool {
        self.faltou
    }

    /// Um negocio chegou. Em `out`, os que ficaram resolvidos agora, cada um com a hora do relogio no lugar da dele.
    pub fn chegar(&mut self, n: &Negocio, out: &mut Vec<Negocio>) {
        out.clear();
        if self.bloco.is_empty() && self.agora.map_or(true, |a| n.ms <= a + SALTO_MS) {
            let ms = self.agora.map_or(n.ms, |a| a.max(n.ms));
            self.agora = Some(ms);
            out.push(Negocio { ms, ..*n });
            return;
        }
        self.fila.clear();
        self.soltos.clear();
        self.fila.push_back(*n);
        while let Some(n) = self.fila.pop_front() {
            if self.bloco.is_empty() {
                if self.agora.map_or(true, |a| n.ms <= a + SALTO_MS) {
                    self.agora = Some(self.agora.map_or(n.ms, |a| a.max(n.ms)));
                    self.soltos.push(n);
                } else {
                    self.bloco.push(n);
                }
                continue;
            }
            let ancora = self.bloco[0].ms;
            if n.ms >= ancora - SALTO_MS {
                self.bloco.push(n);
                if self.bloco.len() <= CONFIRMAM {
                    continue;
                }
                // o salto se confirmou
                let parou = self.agora.unwrap_or(ancora);
                self.faltou |= ancora - parou >= FALTOU_MS && no_horario(parou) && self.bloco.iter().all(|x| x.tipo != TT_LEILAO);
                self.agora = Some(ancora);
            } else {
                self.fila.push_front(n); // era um negocio solto com a hora errada
            }
            self.soltos.push(self.bloco[0]);
            for &x in self.bloco[1..].iter().rev() {
                self.fila.push_front(x);
            }
            self.bloco.clear();
        }
        if let Some(ms) = self.agora {
            out.extend(self.soltos.iter().map(|n| Negocio { ms, ..*n }));
        }
    }
}

/// "HH:MM" em segundos do dia.
pub fn hora(s: &str) -> Option<i64> {
    let (h, m) = s.trim().split_once(':')?;
    let (h, m) = (h.parse::<i64>().ok()?, m.split(':').next()?.parse::<i64>().ok()?);
    ((0..24).contains(&h) && (0..60).contains(&m)).then_some(h * 3600 + m * 60)
}
