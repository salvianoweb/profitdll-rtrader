//! O atraso de cada ordem de sinal, so' pela hora da BOLSA: do negocio que fez o motor decidir ao negocio da nossa execucao.
//!
//! A corretora tem muitos clientes, e no mesmo instante ha' negocio de outros com o mesmo preco. Por isso a medida e' uma
//! faixa (o primeiro e o ultimo candidato), nunca um numero so' que finge certeza.

use crate::mesa::Papel;
use crate::nucleo::DoSinal;
use crate::tipos::*;

/// O aviso da execucao anda ate' ~30 ms a' frente da hora da bolsa; a fita dela pode chegar bem depois.
const FOLGA_MS: Ms = 30;
const ESPERA_MS: Ms = 5_000;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Medida {
    pub r: Ref,
    pub dono: Dono,
    pub papel: Papel,
    pub ativo: Ativo,
    /// a hora da bolsa do negocio do sinal
    pub sinal: Ms,
    /// ms ate' o primeiro e ate' o ultimo candidato; `None` = a fita nao trouxe nenhum
    pub faixa: Option<(Ms, Ms)>,
}

struct Aberta {
    s: DoSinal,
    /// (a hora local do aviso, o preco)
    executou: Option<(Ms, f64)>,
    vistos: Vec<(Ms, f64)>,
}

/// `agente` = o numero da corretora na fita.
pub struct Atraso {
    pub agente: i32,
    abertas: Vec<Aberta>,
    pub medidas: Vec<Medida>,
    contadas: usize,
}

impl Atraso {
    pub fn novo(agente: i32) -> Atraso {
        Atraso { agente, abertas: Vec::new(), medidas: Vec::new(), contadas: 0 }
    }

    pub fn enviou(&mut self, s: DoSinal) {
        self.abertas.push(Aberta { s, executou: None, vistos: Vec::new() });
    }

    pub fn executou(&mut self, r: Ref, local: Ms, preco: f64) {
        if let Some(a) = self.abertas.iter_mut().find(|a| a.s.r == r && a.executou.is_none()) {
            a.executou = Some((local, preco));
        }
    }

    /// Recusada ou cancelada: nao ha' o que medir.
    pub fn morreu(&mut self, r: Ref) {
        self.abertas.retain(|a| a.s.r != r || a.executou.is_some());
    }

    #[inline]
    pub fn negocio(&mut self, a: Ativo, n: &Negocio) {
        if self.abertas.is_empty() {
            return; // quase sempre
        }
        for x in self.abertas.iter_mut().filter(|x| x.s.ativo == a && n.ms >= x.s.ms) {
            let (nosso, agride) = if x.s.lado == Lado::Compra { (n.comprador, 2) } else { (n.vendedor, 3) };
            if nosso == self.agente && n.tipo == agride {
                x.vistos.push((n.ms, n.preco));
            }
        }
        let medidas = &mut self.medidas;
        self.abertas.retain(|x| {
            let Some((local, preco)) = x.executou else { return n.ms - x.s.ms < 10 * 60_000 };
            if x.s.ativo != a || n.ms < local + ESPERA_MS {
                return true;
            }
            let bate = x.vistos.iter().filter(|v| v.1 == preco && v.0 <= local + FOLGA_MS).map(|v| v.0 - x.s.ms);
            let faixa = bate.clone().min().zip(bate.max());
            medidas.push(Medida { r: x.s.r, dono: x.s.dono, papel: x.s.papel, ativo: a, sinal: x.s.ms, faixa });
            false
        });
    }

    /// A proxima medida que ainda nao se contou.
    #[inline]
    pub fn nova(&mut self) -> Option<Medida> {
        let m = *self.medidas.get(self.contadas)?;
        self.contadas += 1;
        Some(m)
    }

    /// De um sinal: as medianas do primeiro e do ultimo candidato, e quantas ordens as sustentam.
    pub fn resumo(&self, d: Dono) -> Option<(Ms, Ms, usize)> {
        let f: Vec<(Ms, Ms)> = self.medidas.iter().filter(|m| m.dono == d).filter_map(|m| m.faixa).collect();
        let meio = |mut v: Vec<Ms>| {
            v.sort_unstable();
            v.get(v.len() / 2).copied()
        };
        Some((meio(f.iter().map(|x| x.0).collect())?, meio(f.iter().map(|x| x.1).collect())?, f.len()))
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    fn n(ms: Ms, preco: f64, comprador: i32, tipo: i32) -> Negocio {
        Negocio { ms, preco, qtd: 1, comprador, vendedor: 1, tipo }
    }
    const S: DoSinal = DoSinal { r: 7, dono: Dono::TODOS[0], papel: Papel::Entrada, ativo: Ativo::Win, lado: Lado::Compra, ms: 1000 };

    #[test]
    fn a_faixa_vai_do_primeiro_ao_ultimo_candidato() {
        let mut a = Atraso::novo(120);
        a.enviou(S);
        a.negocio(Ativo::Win, &n(1005, 100.0, 120, 3)); // vendedor agrediu: nao e' nossa
        a.negocio(Ativo::Win, &n(1010, 105.0, 120, 2)); // outro preco
        a.negocio(Ativo::Win, &n(1015, 100.0, 3, 2)); // outra corretora
        a.negocio(Ativo::Wdo, &n(1016, 100.0, 120, 2)); // outro ativo
        a.negocio(Ativo::Win, &n(1030, 100.0, 120, 2));
        a.executou(7, 1060, 100.0); // o aviso chega antes de o resto da fita
        a.negocio(Ativo::Win, &n(1042, 100.0, 120, 2));
        a.negocio(Ativo::Win, &n(1200, 100.0, 120, 2)); // depois do aviso: nao pode ser a nossa
        assert!(a.medidas.is_empty());
        a.negocio(Ativo::Win, &n(6100, 100.0, 3, 2));
        assert_eq!(a.medidas[0].faixa, Some((30, 42)));
        assert_eq!((a.resumo(Dono::TODOS[0]), a.resumo(Dono::Manual)), (Some((30, 42, 1)), None));
        assert!(a.abertas.is_empty());
    }

    #[test]
    fn sem_candidato_diz_que_nao_sabe() {
        let mut a = Atraso::novo(120);
        a.enviou(S);
        a.executou(7, 1060, 100.0);
        a.negocio(Ativo::Win, &n(9000, 100.0, 3, 2));
        assert_eq!((a.medidas[0].faixa, a.resumo(Dono::TODOS[0])), (None, None));
        a.enviou(DoSinal { r: 8, ..S });
        a.morreu(8);
        assert!(a.abertas.is_empty());
    }
}
