//! A corretora de mentira: guarda as ordens como a bolsa guardaria, com atraso na ida e na volta, execucao parcial,
//! recusa, cancelamento que perde a corrida e aviso que nao chega. Serve a' fita e aos testes; nada aqui fala com a DLL.

use crate::mesa::{Ns, DE_FORA};
use crate::tipos::*;

const MS: Ns = 1_000_000;

/// Um gerador pequeno e repetivel (splitmix64): a mesma semente da' o mesmo dia.
#[derive(Clone)]
pub struct Sorte(pub u64);
impl Sorte {
    pub fn um(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 53) as f64
    }
    pub fn entre(&mut self, a: i64, b: i64) -> i64 {
        a + (self.um() * (b - a + 1) as f64) as i64
    }
    pub fn vez(&mut self, chance: f64) -> bool {
        self.um() < chance
    }
}

/// Como esta corretora se comporta.
#[derive(Clone, Copy, Debug)]
pub struct Jeito {
    /// ms de ida da ordem que abre, e das outras
    pub ida_entrada: (i64, i64),
    pub ida: (i64, i64),
    pub volta: (i64, i64),
    /// pontos contra em toda ordem a mercado
    pub deslize: f64,
    pub recusa: f64,
    pub parcial: f64,
    /// a chance de um aviso de ordem sumir (a consulta e a posicao sempre chegam)
    pub some: f64,
}

impl Jeito {
    /// A conta do estudo: a entrada no 1o negocio 41 ms depois, o resto no negocio que o pede, 2,5 pontos contra.
    pub const ESTUDO: Jeito =
        Jeito { ida_entrada: (41, 41), ida: (0, 0), volta: (0, 0), deslize: 2.5, recusa: 0.0, parcial: 0.0, some: 0.0 };
    /// O que se mediu na conta real num momento calmo.
    pub const REAL: Jeito =
        Jeito { ida_entrada: (10, 25), ida: (6, 20), volta: (4, 12), deslize: 2.5, recusa: 0.0, parcial: 0.0, some: 0.0 };
}

struct Guardada {
    r: Ref,
    ativo: Ativo,
    lado: Lado,
    qtd: i64,
    preco: f64,
    disparo: f64,
    executada: i64,
    medio: f64,
    estado: EstadoOrdem,
}

pub struct Corretora {
    pub jeito: Jeito,
    pub sorte: Sorte,
    ordens: Vec<Guardada>,
    indo: Vec<(Ns, u64, Comando)>,
    voltando: Vec<(Ns, u64, Evento)>,
    n: u64,
    pub posicao: [i64; N_ATIVOS],
    pub medio: [f64; N_ATIVOS],
    ultimo: [f64; N_ATIVOS],
    /// a maior posicao (em modulo) que ja' existiu em cada ativo
    pub maior: [i64; N_ATIVOS],
    /// cada execucao: (quando, ordem, ativo, lado, qtd, preco)
    pub execucoes: Vec<(Ns, Ref, Ativo, Lado, i64, f64)>,
}

impl Corretora {
    pub fn nova(jeito: Jeito, semente: u64) -> Corretora {
        Corretora {
            jeito, sorte: Sorte(semente), ordens: Vec::new(), indo: Vec::new(), voltando: Vec::new(), n: 0,
            posicao: [0; 3], medio: [0.0; 3], ultimo: [0.0; 3], maior: [0; 3], execucoes: Vec::new(),
        }
    }

    pub fn vivas(&self, a: Ativo) -> usize {
        self.ordens.iter().filter(|o| o.ativo == a && o.estado == EstadoOrdem::Viva).count()
    }

    pub fn ordens_vivas(&self) -> Vec<Ref> {
        self.ordens.iter().filter(|o| o.estado == EstadoOrdem::Viva).map(|o| o.r).collect()
    }

    pub fn parada(&self) -> bool {
        self.indo.is_empty() && self.voltando.is_empty()
    }

    pub fn receber(&mut self, agora: Ns, comandos: &[Comando], abre: impl Fn(Ref) -> bool) {
        for &c in comandos {
            let entrada = matches!(c, Comando::Mercado { r, .. } if abre(r));
            let (a, b) = if entrada { self.jeito.ida_entrada } else { self.jeito.ida };
            self.n += 1;
            let quando = agora + self.sorte.entre(a, b) * MS;
            self.indo.push((quando, self.n, c));
        }
    }

    fn avisar(&mut self, agora: Ns, ev: Evento, sempre: bool) {
        if !sempre && self.sorte.vez(self.jeito.some) {
            return;
        }
        let (a, b) = self.jeito.volta;
        self.n += 1;
        self.voltando.push((agora + self.sorte.entre(a, b) * MS, self.n, ev));
    }

    fn situacao(&mut self, agora: Ns, i: usize, sempre: bool) {
        let o = &self.ordens[i];
        let s = Situacao { executada: o.executada, medio: o.medio, estado: o.estado };
        self.avisar(agora, Evento::Ordem(o.r, s), sempre);
    }

    fn executar(&mut self, agora: Ns, i: usize, preco: f64) {
        let resta = self.ordens[i].qtd - self.ordens[i].executada;
        let em_partes = resta > 1 && self.sorte.vez(self.jeito.parcial);
        let partes = if em_partes { vec![1, resta - 1] } else { vec![resta] };
        for q in partes {
            let o = &mut self.ordens[i];
            o.medio = (o.medio * o.executada as f64 + preco * q as f64) / (o.executada + q) as f64;
            o.executada += q;
            if o.executada >= o.qtd {
                o.estado = EstadoOrdem::Executada;
            }
            let (a, s, r, lado) = (o.ativo as usize, o.lado.sinal() * q, o.r, o.lado);
            let antes = self.posicao[a];
            if antes == 0 || (antes > 0) == (s > 0) {
                self.medio[a] = (self.medio[a] * antes.abs() as f64 + preco * q as f64) / (antes.abs() + q) as f64;
            } else if q > antes.abs() {
                self.medio[a] = preco;
            }
            self.posicao[a] += s;
            if self.posicao[a] == 0 {
                self.medio[a] = 0.0;
            }
            self.maior[a] = self.maior[a].max(self.posicao[a].abs());
            self.execucoes.push((agora, r, Ativo::TODOS[a], lado, q, preco));
            self.situacao(agora, i, false);
        }
    }

    /// O operador zera por fora, a mercado.
    pub fn zerar_por_fora(&mut self, agora: Ns, a: Ativo) {
        let (i, q) = (a as usize, self.posicao[a as usize]);
        if q != 0 {
            let lado = Lado::de(q).oposto();
            let preco = self.ultimo[i] + lado.f() * self.jeito.deslize;
            (self.posicao[i], self.medio[i]) = (0, 0.0);
            self.execucoes.push((agora, 0, a, lado, q.abs(), preco));
            self.avisar(agora + DE_FORA, Evento::Fora(a, lado, q.abs(), preco), false);
        }
    }

    /// Um negocio da fita: move o preco e executa o que ele alcanca.
    pub fn negocio(&mut self, agora: Ns, a: Ativo, preco: f64) {
        self.ultimo[a as usize] = preco;
        self.chegar(agora);
        for i in 0..self.ordens.len() {
            let o = &mut self.ordens[i];
            if o.ativo != a || o.estado != EstadoOrdem::Viva {
                continue;
            }
            let s = o.lado.f();
            if o.disparo > 0.0 {
                if (preco - o.disparo) * s < 0.0 {
                    continue;
                }
                o.disparo = 0.0; // disparou: agora e' uma limite
            }
            if (preco - o.preco) * s <= 0.0 {
                let p = preco;
                self.executar(agora, i, p);
            }
        }
    }

    /// O que ja' teve tempo de chegar a' bolsa.
    pub fn chegar(&mut self, agora: Ns) {
        while let Some(k) = (0..self.indo.len()).filter(|&k| self.indo[k].0 <= agora).min_by_key(|&k| (self.indo[k].0, self.indo[k].1)) {
            if let Comando::Mercado { ativo, .. } = self.indo[k].2 {
                if self.ultimo[ativo as usize] <= 0.0 {
                    return;
                }
            }
            let (_, _, c) = self.indo.swap_remove(k);
            self.fazer(agora, c);
        }
    }

    fn fazer(&mut self, agora: Ns, c: Comando) {
        let nova = |r, ativo, lado, qtd, preco, disparo| Guardada {
            r, ativo, lado, qtd, preco, disparo, executada: 0, medio: 0.0, estado: EstadoOrdem::Viva,
        };
        let o = match c {
            Comando::Mercado { r, ativo, lado, qtd } => nova(r, ativo, lado, qtd, 0.0, 0.0),
            Comando::Limite { r, ativo, lado, qtd, preco } => nova(r, ativo, lado, qtd, preco, 0.0),
            Comando::Stop { r, ativo, lado, qtd, disparo, limite } => nova(r, ativo, lado, qtd, limite, disparo),
            Comando::Alterar { r, qtd, preco, disparo } => {
                let i = self.ordens.iter().position(|o| o.r == r);
                let recusa = self.sorte.vez(self.jeito.recusa);
                let ok = i.is_some_and(|i| {
                    let o = &mut self.ordens[i];
                    let pode = o.estado == EstadoOrdem::Viva && qtd > o.executada && !recusa;
                    if pode {
                        (o.qtd, o.preco) = (qtd, preco);
                        if o.disparo > 0.0 {
                            o.disparo = disparo;
                        }
                    }
                    pode
                });
                return self.avisar(agora, Evento::Alteracao(r, ok), false);
            }
            Comando::Cancelar { r } => {
                let i = self.ordens.iter().position(|o| o.r == r);
                let ok = i.is_some_and(|i| self.ordens[i].estado == EstadoOrdem::Viva) && !self.sorte.vez(self.jeito.recusa);
                self.avisar(agora, Evento::Cancelamento(r, ok), false);
                if let (true, Some(i)) = (ok, i) {
                    self.ordens[i].estado = EstadoOrdem::Cancelada;
                    self.situacao(agora, i, false);
                }
                return;
            }
            Comando::Consultar { r } => {
                if let Some(i) = self.ordens.iter().position(|o| o.r == r) {
                    self.situacao(agora, i, true);
                }
                return;
            }
        };
        let (mercado, a, s, stop) = (o.preco == 0.0, o.ativo as usize, o.lado.f(), o.disparo);
        self.ordens.push(o);
        let i = self.ordens.len() - 1;
        // o stop que nasce do lado errado do preco e' recusado, como na bolsa
        if self.sorte.vez(self.jeito.recusa) || stop > 0.0 && (self.ultimo[a] - stop) * s >= 0.0 {
            self.ordens[i].estado = EstadoOrdem::Recusada;
            self.situacao(agora, i, false);
        } else if mercado {
            self.executar(agora, i, self.ultimo[a] + s * self.jeito.deslize);
        } else if stop == 0.0 && (self.ultimo[a] - self.ordens[i].preco) * s <= 0.0 {
            self.executar(agora, i, self.ultimo[a]);
        } else {
            self.situacao(agora, i, false);
        }
    }

    /// O proximo aviso que ja' chegou ao motor.
    pub fn aviso(&mut self, agora: Ns) -> Option<(Ns, Evento)> {
        let k = (0..self.voltando.len()).filter(|&k| self.voltando[k].0 <= agora).min_by_key(|&k| (self.voltando[k].0, self.voltando[k].1))?;
        let (t, _, ev) = self.voltando.swap_remove(k);
        Some((t, ev))
    }
}
