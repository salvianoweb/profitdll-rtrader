//! O que fecha uma posicao aberta: a saida propria de cada sinal e as protecoes do operador. Aqui so' se decide; quem manda
//! ordem e' a `mesa`. Cada um responde duas perguntas: "este negocio fecha a posicao?" e "onde ficam as pernas na corretora?".

use crate::relogio::segundo_do_dia;
use crate::tipos::{Lado, Motivo, Ms, Negocio};

/// Todo sinal zera nesta hora.
pub const ZERAGEM_S: i64 = 17 * 3600 + 30 * 60;

/// Os niveis que vao a' corretora como ordens: o stop (ja' com o trailing) e o alvo.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Niveis {
    pub stop: Option<f64>,
    pub alvo: Option<f64>,
}

/// Uma fracao da unidade do dia em pontos: multiplo do tick, no minimo um tick, o meio arredonda ao par (como o estudo).
fn pontos(fracao: f64, u: f64, tick: f64) -> f64 {
    tick.max((fracao * u / tick).round_ties_even() * tick)
}

/// A saida de um sinal, em fracoes da unidade do dia.
#[derive(Clone, Copy, Debug)]
pub struct Receita {
    pub stop: f64,
    pub alvo: f64,
    pub gatilho: f64,
    pub recuo: f64,
    /// no alvo, com o dia do sinal positivo, nao fecha: segue com o trailing (este recuo ou o de antes, o mais curto)
    pub segue: Option<f64>,
}

/// O que a operacao precisa saber antes de a entrada executar.
#[derive(Clone, Copy, Debug, Default)]
pub struct Plano {
    /// a unidade do dia, em pontos
    pub u: f64,
    /// quanto ela pode durar; 0 = sem prazo
    pub prazo: Ms,
    /// o resultado do dia do sinal antes dela, em R$
    pub antes: f64,
}

/// A operacao de um sinal. Tudo conta do preco do 1o contrato: a dobra nao muda stop, alvo nem trailing.
#[derive(Clone, Copy, Debug)]
pub struct Operacao {
    pub lado: Lado,
    pub entrada: f64,
    pub lote: i64,
    pub stop: f64,
    pub alvo: f64,
    pub gatilho: f64,
    pub recuo: f64,
    /// quanto contra a entrada pede a dobra
    pub dobra: f64,
    pub dobrou: bool,
    /// a hora em que o prazo acaba
    pub ate: Ms,
    pub antes: f64,
    /// o recuo de depois do alvo; `None` = o alvo fecha
    pub segue: Option<f64>,
    /// passou do alvo e segue
    pub passou: bool,
    /// o melhor ganho em pontos desde a entrada (o 1o negocio o inicia)
    melhor: Option<f64>,
    pub armado: bool,
}

/// O que um negocio pede a' operacao.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Passo {
    Nada,
    Dobrar,
    Sair(Motivo),
}

impl Operacao {
    pub fn nova(r: &Receita, p: Plano, lado: Lado, entrada: f64, lote: i64, hora: Ms) -> Operacao {
        let em = |fracao| pontos(fracao, p.u, 5.0);
        let stop = em(r.stop);
        Operacao {
            lado, entrada, lote, stop, alvo: em(r.alvo), gatilho: em(r.gatilho), recuo: em(r.recuo), dobra: 0.5 * stop,
            dobrou: false, ate: if p.prazo > 0 { hora + p.prazo } else { Ms::MAX }, antes: p.antes, segue: r.segue.map(em),
            passou: false, melhor: None, armado: false,
        }
    }

    /// Um negocio, na ordem do estudo: a zeragem e o prazo, o trailing (com o extremo deste negocio), o stop, o alvo, a
    /// dobra. `no_alvo` = o que a operacao daria, em R$ e com as taxas, se fechasse no alvo.
    pub fn passo(&mut self, hora: Ms, preco: f64, no_alvo: f64) -> Passo {
        if segundo_do_dia(hora) >= ZERAGEM_S {
            return Passo::Sair(Motivo::Zeragem);
        }
        let favor = (preco - self.entrada) * self.lado.f();
        let melhor = self.melhor.map_or(favor, |m| m.max(favor));
        self.melhor = Some(melhor);
        if self.passou {
            return if favor <= melhor - self.recuo_de_agora() { Passo::Sair(Motivo::Trailing) } else { Passo::Nada };
        }
        if hora >= self.ate {
            return Passo::Sair(Motivo::Prazo);
        }
        self.armado |= melhor >= self.gatilho;
        if self.armado && favor <= melhor - self.recuo {
            Passo::Sair(Motivo::Trailing)
        } else if -favor >= self.stop {
            Passo::Sair(Motivo::Stop)
        } else if favor >= self.alvo {
            self.passou = self.segue_no_alvo(no_alvo);
            if self.passou { Passo::Nada } else { Passo::Sair(Motivo::Alvo) }
        } else if !self.dobrou && !self.armado && -favor >= self.dobra {
            Passo::Dobrar
        } else {
            Passo::Nada
        }
    }

    fn segue_no_alvo(&self, no_alvo: f64) -> bool {
        self.segue.is_some() && self.antes + no_alvo > 0.0
    }

    /// Depois do alvo: o recuo mais curto entre o da continuacao e o do trailing, se armado.
    fn recuo_de_agora(&self) -> f64 {
        let s = self.segue.unwrap_or(f64::MAX);
        if self.armado { s.min(self.recuo) } else { s }
    }

    pub fn niveis(&self, no_alvo: f64) -> Niveis {
        let s = self.lado.f();
        let mut stop = -self.stop;
        match self.melhor {
            Some(m) if self.passou => stop = stop.max(m - self.recuo_de_agora()),
            Some(m) if self.armado => stop = stop.max(m - self.recuo),
            _ => {}
        }
        let fecha = !self.passou && !self.segue_no_alvo(no_alvo);
        Niveis { stop: Some(self.entrada + s * stop), alvo: fecha.then_some(self.entrada + s * self.alvo) }
    }
}

/// As protecoes que o operador poe ao vivo (`manual_operacao`, `manual_sinal`). Os campos tem o nome do comando.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Protecoes {
    pub stop_preco: Option<f64>,
    pub gain_preco: Option<f64>,
    pub stop_pts: Option<f64>,
    pub gain_pts: Option<f64>,
    pub piso_ganho_reais: Option<f64>,
    pub piso_ganho_pts: Option<f64>,
    pub piso_gatilho_reais: Option<f64>,
    pub piso_gatilho_pts: Option<f64>,
    pub trail_gatilho_pts: Option<f64>,
    pub trail_dist_pts: Option<f64>,
}

impl Protecoes {
    pub fn vazia(&self) -> bool {
        *self == Protecoes::default()
    }

    /// As de agora por cima das que ja' existiam: so' muda o campo que veio.
    pub fn por_cima(self, antes: Protecoes) -> Protecoes {
        macro_rules! junta { ($($c:ident),*) => { Protecoes { $($c: self.$c.or(antes.$c)),* } } }
        junta!(stop_preco, gain_preco, stop_pts, gain_pts, piso_ganho_reais, piso_ganho_pts, piso_gatilho_reais,
               piso_gatilho_pts, trail_gatilho_pts, trail_dist_pts)
    }
}

/// O estado das protecoes do operador numa posicao. O extremo e o piso so' contam negocio de depois do comando.
#[derive(Clone, Copy, Debug, Default)]
pub struct GestaoManual {
    pub p: Protecoes,
    desde: Ms,
    melhor: f64,
    pub trail_armado: bool,
    pub piso_armado: bool,
}

impl GestaoManual {
    /// Outra posicao com os mesmos pedidos: o que a de antes armou nao vale para esta.
    pub fn recomecar(&mut self) {
        (self.melhor, self.trail_armado, self.piso_armado) = (f64::MIN, false, false);
    }

    pub fn definir(&mut self, novas: Protecoes, agora: Ms) {
        let (p, antes) = (novas.por_cima(self.p), self.p);
        // so' recomeca o que este comando mudou: mexer no alvo nao solta o trailing nem o piso ja' armados
        if (p.trail_gatilho_pts, p.trail_dist_pts) != (antes.trail_gatilho_pts, antes.trail_dist_pts) {
            (self.desde, self.melhor, self.trail_armado) = (agora, f64::MIN, false);
        }
        let do_piso = |p: Protecoes| (p.piso_ganho_reais, p.piso_ganho_pts, p.piso_gatilho_reais, p.piso_gatilho_pts);
        if do_piso(p) != do_piso(antes) {
            (self.desde, self.piso_armado) = (agora, false);
        }
        self.p = p;
    }

    /// O que ja' armou, para atravessar um reinicio: o melhor ganho, o trailing e o piso.
    pub fn armado(&self) -> (Option<f64>, bool, bool) {
        (Some(self.melhor).filter(|m| *m > f64::MIN), self.trail_armado, self.piso_armado)
    }
    pub fn rearmar(&mut self, (melhor, trail, piso): (Option<f64>, bool, bool)) {
        (self.melhor, self.trail_armado, self.piso_armado) = (melhor.unwrap_or(f64::MIN), trail, piso);
    }

    /// O preco medio andou `x` pontos a favor (a posicao aumentou): o que ja' armou fica no mesmo preco.
    pub fn andar(&mut self, x: f64) {
        self.melhor -= x;
        if self.piso_armado {
            self.p.piso_ganho_pts = self.p.piso_ganho_pts.map(|p| p - x);
        }
    }

    /// `medio` = o preco pago; `reais_pt` = R$ por ponto da posicao inteira; `na_bolsa` = a ordem de ganho ja' esta' la' e
    /// o ganho sai por ela.
    pub fn passo(&mut self, lado: Lado, medio: f64, reais_pt: f64, n: &Negocio, na_bolsa: bool) -> Option<Motivo> {
        let (s, p) = (lado.f(), self.p);
        let favor = (n.preco - medio) * s;
        let reais = favor * reais_pt;
        if p.stop_preco.is_some_and(|x| (n.preco - x) * s <= 0.0) || p.stop_pts.is_some_and(|x| x > 0.0 && -favor >= x) {
            return Some(Motivo::Stop);
        }
        let ganhou = p.gain_preco.is_some_and(|x| (n.preco - x) * s >= 0.0) || p.gain_pts.is_some_and(|x| x > 0.0 && favor >= x);
        if ganhou && !na_bolsa {
            return Some(Motivo::Alvo);
        }
        if n.ms < self.desde {
            return None;
        }
        let toca = |r: Option<f64>, pt: Option<f64>| r.is_some_and(|x| reais >= x) || pt.is_some_and(|x| favor >= x);
        let perde = |r: Option<f64>, pt: Option<f64>| r.is_some_and(|x| reais <= x) || pt.is_some_and(|x| favor <= x);
        if p.piso_ganho_reais.is_some() || p.piso_ganho_pts.is_some() {
            if self.piso_armado {
                if perde(p.piso_ganho_reais, p.piso_ganho_pts) {
                    return Some(Motivo::Piso);
                }
            } else if p.piso_gatilho_reais.is_some() || p.piso_gatilho_pts.is_some() {
                self.piso_armado = toca(p.piso_gatilho_reais, p.piso_gatilho_pts);
            } else {
                self.piso_armado = toca(p.piso_ganho_reais, p.piso_ganho_pts);
            }
        }
        if let (Some(g), Some(d)) = (p.trail_gatilho_pts, p.trail_dist_pts) {
            self.melhor = self.melhor.max(favor);
            self.trail_armado |= self.melhor >= g;
            if self.trail_armado && self.melhor > f64::MIN && self.melhor - favor >= d {
                return Some(Motivo::Trailing);
            }
        }
        None
    }

    pub fn niveis(&self, lado: Lado, medio: f64, reais_pt: f64) -> Niveis {
        let (s, p) = (lado.f(), self.p);
        let em = |favor: f64| medio + s * favor;
        // o stop que vale e' o mais perto do preco; o alvo tambem
        let mais_perto = |v: &[Option<f64>], sinal: f64| {
            v.iter().flatten().copied().reduce(|a, b| if (a - b) * sinal >= 0.0 { a } else { b })
        };
        let trail = match (self.trail_armado && self.melhor > f64::MIN, p.trail_dist_pts) {
            (true, Some(d)) => Some(em(self.melhor - d)),
            _ => None,
        };
        let piso = if self.piso_armado {
            p.piso_ganho_pts.or(p.piso_ganho_reais.map(|r| r / reais_pt)).map(em)
        } else {
            None
        };
        Niveis {
            stop: mais_perto(&[p.stop_preco, p.stop_pts.filter(|x| *x > 0.0).map(|x| em(-x)), trail, piso], s),
            alvo: mais_perto(&[p.gain_preco, p.gain_pts.filter(|x| *x > 0.0).map(em)], -s),
        }
    }
}

impl Niveis {
    /// Junta os niveis de duas gestoes da mesma posicao: vale o mais perto de cada.
    pub fn junto(self, o: Niveis, lado: Lado) -> Niveis {
        let s = lado.f();
        let pega = |a: Option<f64>, b: Option<f64>, sinal: f64| match (a, b) {
            (Some(x), Some(y)) => Some(if (x - y) * sinal >= 0.0 { x } else { y }),
            (x, y) => x.or(y),
        };
        Niveis { stop: pega(self.stop, o.stop, s), alvo: pega(self.alvo, o.alvo, -s) }
    }

    /// No passo de preco do ativo, sempre para o lado que protege antes.
    pub fn no_tick(self, lado: Lado, tick: f64) -> Niveis {
        let sobe = |x: f64| (x / tick - 1e-9).ceil() * tick;
        let desce = |x: f64| (x / tick + 1e-9).floor() * tick;
        match lado {
            Lado::Compra => Niveis { stop: self.stop.map(sobe), alvo: self.alvo.map(sobe) },
            Lado::Venda => Niveis { stop: self.stop.map(desce), alvo: self.alvo.map(desce) },
        }
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    const DEZ: Ms = 1_797_253_200_000; // 14/12/2026 10:00 de Brasilia
    fn n(preco: f64) -> Negocio {
        Negocio { ms: DEZ, preco, qtd: 1, tipo: 2, ..Default::default() }
    }

    const CURTA: Receita = Receita { stop: 0.10, alvo: 0.05, gatilho: 0.025, recuo: 0.025, segue: None };
    const LONGA: Receita = Receita { stop: 0.20, alvo: 0.50, gatilho: 0.25, recuo: 0.25, segue: Some(0.35) };

    fn op(r: Receita, lado: Lado, entrada: f64) -> Operacao {
        Operacao::nova(&r, Plano { u: 2960.0, prazo: 60_000, antes: 0.0 }, lado, entrada, 1, DEZ)
    }

    #[test]
    fn a_receita_vira_pontos() {
        let ve = |d| {
            let o = op(d, Lado::Compra, 0.0);
            (o.stop, o.alvo, o.gatilho, o.recuo, o.dobra, o.segue)
        };
        assert_eq!(ve(LONGA), (590.0, 1480.0, 740.0, 740.0, 295.0, Some(1035.0)));
        assert_eq!(ve(CURTA), (295.0, 150.0, 75.0, 75.0, 147.5, None));
    }

    #[test]
    fn o_prazo_fecha_e_depois_do_alvo_nao_vale_mais() {
        let mut o = op(LONGA, Lado::Compra, 1000.0);
        assert_eq!(o.passo(DEZ + 59_999, 1001.0, 1.0), Passo::Nada);
        assert_eq!(o.passo(DEZ + 60_000, 1001.0, 1.0), Passo::Sair(Motivo::Prazo));
        let mut o = op(LONGA, Lado::Compra, 1000.0);
        assert_eq!(o.niveis(1.0).alvo, None, "a perna de alvo nao vai: ele segue");
        assert_eq!(o.passo(DEZ, 2500.0, 1.0), Passo::Nada);
        assert!(o.passou);
        assert_eq!(o.passo(DEZ + 90_000, 3000.0, 1.0), Passo::Nada);
        assert_eq!(o.niveis(1.0), Niveis { stop: Some(2260.0), alvo: None });
        assert_eq!(o.passo(DEZ + 90_001, 2260.0, 1.0), Passo::Sair(Motivo::Trailing));
    }

    #[test]
    fn com_o_dia_ainda_negativo_o_alvo_fecha() {
        let mut o = op(LONGA, Lado::Compra, 1000.0);
        o.antes = -400.0;
        assert_eq!(o.niveis(296.0).alvo, Some(2480.0));
        assert_eq!(o.passo(DEZ, 2480.0, 296.0), Passo::Sair(Motivo::Alvo));
        o.antes = -200.0;
        assert_eq!(o.niveis(296.0).alvo, None);
    }

    #[test]
    fn a_estrutura_do_dia_de_u_2960() {
        let o = op(CURTA, Lado::Compra, 166_600.0);
        assert_eq!((o.stop, o.alvo, o.gatilho, o.recuo, o.dobra), (295.0, 150.0, 75.0, 75.0, 147.5));
        assert_eq!(o.niveis(1.0), Niveis { stop: Some(166_305.0), alvo: Some(166_750.0) });
    }

    #[test]
    fn o_meio_arredonda_ao_par() {
        assert_eq!(pontos(0.05, 450.0, 5.0), 20.0); // 4,5 ticks -> 4
        assert_eq!(pontos(0.05, 550.0, 5.0), 30.0); // 5,5 ticks -> 6
        assert_eq!(pontos(0.001, 100.0, 5.0), 5.0);
    }

    #[test]
    fn dobra_uma_vez_arma_o_trailing_e_sai() {
        let mut o = op(CURTA, Lado::Venda, 1000.0);
        assert_eq!(o.passo(DEZ, 1100.0, 1.0), Passo::Nada);
        assert_eq!(o.passo(DEZ, 1150.0, 1.0), Passo::Dobrar);
        o.dobrou = true;
        assert_eq!(o.passo(DEZ, 1160.0, 1.0), Passo::Nada);
        assert_eq!(o.passo(DEZ, 920.0, 1.0), Passo::Nada);
        assert!(o.armado);
        assert_eq!(o.niveis(1.0).stop, Some(995.0));
        assert_eq!(o.passo(DEZ, 995.0, 1.0), Passo::Sair(Motivo::Trailing));
        assert_eq!(o.passo(DEZ + 27_000_000, 990.0, 1.0), Passo::Sair(Motivo::Zeragem));
    }

    #[test]
    fn o_trailing_armado_nao_dobra_e_o_stop_e_o_alvo_saem() {
        let mut o = op(CURTA, Lado::Compra, 1000.0);
        assert_eq!(o.passo(DEZ, 705.0, 1.0), Passo::Sair(Motivo::Stop));
        let mut o2 = op(CURTA, Lado::Compra, 1000.0);
        assert_eq!(o2.passo(DEZ, 1150.0, 1.0), Passo::Sair(Motivo::Alvo));
    }

    #[test]
    fn a_trava_em_reais_do_operador() {
        // comprado em 1 WIN a 1000, 300 pts a favor = R$ 60; trava em R$ 40 e segue subindo
        let mut g = GestaoManual::default();
        g.definir(Protecoes { trail_gatilho_pts: Some(300.0), trail_dist_pts: Some(100.0), piso_ganho_reais: Some(40.0),
                              ..Default::default() }, DEZ);
        assert_eq!(g.passo(Lado::Compra, 1000.0, 0.2, &n(1300.0), false), None);
        assert!(g.trail_armado && g.piso_armado);
        assert_eq!(g.niveis(Lado::Compra, 1000.0, 0.2).stop, Some(1200.0));
        assert_eq!(g.passo(Lado::Compra, 1000.0, 0.2, &n(1400.0), false), None);
        assert_eq!(g.niveis(Lado::Compra, 1000.0, 0.2).stop, Some(1300.0));
        assert_eq!(g.passo(Lado::Compra, 1000.0, 0.2, &n(1300.0), false), Some(Motivo::Trailing));
    }

    #[test]
    fn o_negocio_de_antes_do_comando_nao_arma() {
        let mut g = GestaoManual::default();
        g.definir(Protecoes { trail_gatilho_pts: Some(100.0), trail_dist_pts: Some(50.0), ..Default::default() }, DEZ + 1);
        assert_eq!(g.passo(Lado::Venda, 1000.0, 0.2, &n(800.0), false), None);
        assert!(!g.trail_armado);
    }

    #[test]
    fn so_muda_o_campo_que_veio_e_vale_o_mais_perto() {
        let mut g = GestaoManual::default();
        g.definir(Protecoes { stop_pts: Some(200.0), ..Default::default() }, 0);
        g.definir(Protecoes { gain_pts: Some(100.0), stop_preco: Some(1150.0), ..Default::default() }, 0);
        let v = g.niveis(Lado::Venda, 1000.0, 0.2);
        assert_eq!(v, Niveis { stop: Some(1150.0), alvo: Some(900.0) });
        let j = v.junto(Niveis { stop: Some(1100.0), alvo: Some(850.0) }, Lado::Venda);
        assert_eq!(j, Niveis { stop: Some(1100.0), alvo: Some(900.0) });
    }

    #[test]
    fn os_niveis_caem_no_passo_do_preco() {
        let v = Niveis { stop: Some(1002.5), alvo: Some(1097.5) };
        assert_eq!(v.no_tick(Lado::Compra, 5.0), Niveis { stop: Some(1005.0), alvo: Some(1100.0) });
        assert_eq!(v.no_tick(Lado::Venda, 5.0), Niveis { stop: Some(1000.0), alvo: Some(1095.0) });
        assert_eq!(Niveis { stop: Some(1000.0), alvo: None }.no_tick(Lado::Compra, 5.0).stop, Some(1000.0));
    }

    #[test]
    fn o_stop_so_na_perda_e_o_piso_so_depois_de_tocado() {
        let n = |preco: f64| Negocio { ms: 10, preco, ..Default::default() };
        for l in [Lado::Compra, Lado::Venda] {
            let em = |favor: f64| n(1000.0 + l.f() * favor);
            let mut g = GestaoManual::default();
            g.definir(Protecoes { stop_pts: Some(100.0), ..Default::default() }, 0);
            assert_eq!([150.0, 0.0, -99.0].map(|x| g.passo(l, 1000.0, 0.2, &em(x), false)), [None; 3], "{l:?}");
            assert_eq!(g.passo(l, 1000.0, 0.2, &em(-100.0), false), Some(Motivo::Stop), "{l:?}");
            let mut g = GestaoManual::default();
            g.definir(Protecoes { piso_ganho_reais: Some(20.0), ..Default::default() }, 0);
            // R$ 20 = 100 pts: antes de chegar la' ele nao fecha nada nem poe stop
            assert_eq!([-50.0, 10.0, 99.0].map(|x| g.passo(l, 1000.0, 0.2, &em(x), false)), [None; 3], "{l:?}");
            assert_eq!(g.niveis(l, 1000.0, 0.2).stop, None);
            assert_eq!([100.0, 150.0, 101.0].map(|x| g.passo(l, 1000.0, 0.2, &em(x), false)), [None; 3], "{l:?}");
            assert_eq!(g.niveis(l, 1000.0, 0.2).stop, Some(em(100.0).preco));
            assert_eq!(g.passo(l, 1000.0, 0.2, &em(100.0), false), Some(Motivo::Piso), "{l:?}");
        }
    }
}
