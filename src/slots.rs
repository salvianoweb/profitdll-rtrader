//! Os slots: cada sinal do motor e' um arquivo em `slots/` e uma linha da lista daqui. O nome do arquivo e' o nome do sinal,
//! em todo lugar: no registro, no MCP (`sinal_ligado_<nome>`), no estado gravado e nos ajustes permanentes.
//!
//! Por um sinal: `slots/<nome>.rs`, com a `FICHA` e o calculo, e a linha na lista. Tirar: apagar a linha (e o arquivo).
//! A ordem da lista e' a da vez, quando dois sinais nascem no mesmo negocio.

use crate::ciclo::MINUTOS;
use crate::gestao::Receita;
use crate::sinais::{com_latencia, Preparo, Sinal};
use crate::tipos::{Lado, Ms, Negocio};

// a lista fica logo depois desta receita
/// Da lista saem o modulo de cada sinal, o `Dono`, quantos sao e os nomes.
macro_rules! slots {
    ($($arquivo:ident $sinal:ident),* $(,)?) => {
        $(pub mod $arquivo;)*

        /// De quem e' a posicao: um dos sinais do WIN ou o operador.
        #[derive(Clone, Copy, PartialEq, Eq, Debug)]
        pub enum Dono {
            $($sinal,)*
            Manual,
        }

        pub const N_SINAIS: usize = Dono::Manual as usize;
        pub const N_DONOS: usize = N_SINAIS + 1;

        impl Dono {
            pub const SINAIS: [Dono; N_SINAIS] = [$(Dono::$sinal),*];
            pub const TODOS: [Dono; N_DONOS] = [$(Dono::$sinal,)* Dono::Manual];

            pub fn nome(self) -> &'static str {
                match self {
                    $(Dono::$sinal => stringify!($arquivo),)*
                    Dono::Manual => "manual",
                }
            }
            pub fn ficha(self) -> Option<&'static Ficha> {
                match self {
                    $(Dono::$sinal => Some(&$arquivo::FICHA),)*
                    Dono::Manual => None,
                }
            }
            /// O aviso de que a regua desligou o sinal.
            pub fn reprovado(self) -> &'static str {
                match self {
                    $(Dono::$sinal => concat!("a regua desligou o ", stringify!($arquivo), ": so' o operador religa"),)*
                    Dono::Manual => "",
                }
            }
            pub fn sinal(self) -> bool {
                self != Dono::Manual
            }
        }
    };
}

// O motor que opera. Vazia: so' o manual opera.
#[cfg(not(any(test, feature = "ensaio")))]
slots! {}

// Os testes: dois sinais de prova, para o mecanismo continuar provado com a lista de cima vazia.
#[cfg(any(test, feature = "ensaio"))]
slots! {
    prova1 Prova1,
    prova2a05 Prova2a05,
}

/// Este programa tem os sinais de prova? Se tem, ele nao sobe o motor.
pub const ENSAIO: bool = cfg!(any(test, feature = "ensaio"));

/// O calculo dos sinais de prova: pede a entrada no negocio com a quantidade marcada, se o preparo chegou.
#[cfg(any(test, feature = "ensaio"))]
pub struct Marcado(pub i64);

#[cfg(any(test, feature = "ensaio"))]
impl Calculo for Marcado {
    fn negocio(&mut self, n: &Negocio, dia: &Dia, out: &mut Vec<Sinal>) {
        if dia.pronto && n.qtd == self.0 {
            dia.pedir(out, n.ms, if n.tipo == 3 { Lado::Venda } else { Lado::Compra }, 0);
        }
    }
}

/// O que o motor precisa saber de um sinal alem do calculo.
pub struct Ficha {
    pub saida: Receita,
    pub regua: Regua,
    /// opera no dia em que o WIN troca de contrato?
    pub na_troca: bool,
    /// o calculo de um dia novo; recebe o ms em que ele comeca
    pub novo: fn(Ms) -> Box<dyn Calculo>,
}

/// A conta de um sinal, negocio a negocio, no WIN.
pub trait Calculo: Send {
    /// O negocio como a bolsa o gravou, antes do relogio dos sinais; o leilao tambem passa.
    fn cru(&mut self, _n: &Negocio) {}
    /// O negocio com a hora do relogio dos sinais, sem o leilao. O pedido de entrada vai por `dia.pedir`.
    fn negocio(&mut self, n: &Negocio, dia: &Dia, out: &mut Vec<Sinal>);
}

/// O que um sinal ve do dia alem do negocio.
pub struct Dia<'a> {
    pub dono: Dono,
    pub zero: Ms,
    pub preparo: &'a Preparo,
    /// o preparo da manha chegou inteiro
    pub pronto: bool,
    /// os fechamentos de 1 min ate' aqui, pela hora do relogio
    pub fechou: &'a [f64; MINUTOS],
}

impl Dia<'_> {
    /// Pede a entrada decidida no negocio de `ms`: vale do ms seguinte, com a latencia do estudo. `prazo` 0 = sem prazo.
    pub fn pedir(&self, out: &mut Vec<Sinal>, ms: Ms, lado: Lado, prazo: Ms) {
        out.push(Sinal { dono: self.dono, ms: com_latencia(ms + 1), lado, prazo, decisao: ms });
    }
}

/// A regua que tira o sinal, fixada antes de ele entrar.
#[derive(Clone, Copy, Debug)]
pub enum Regua {
    /// o motor desliga sozinho, entre um pregao e outro: esta queda desde a entrada, em R$, ou os ultimos pregoes com operacao
    /// somando menos que zero
    Onda { queda: f64, pregoes: usize },
    /// por operacao, medida no confronto da manha: as ultimas N somando ate' este valor. O motor nao desliga sozinho.
    Operacoes(&'static [(usize, f64)]),
}

impl Regua {
    /// Pelos pregoes com operacao (o dia e o resultado), o motor deve desligar?
    pub fn desliga(&self, h: &[(i64, f64)]) -> bool {
        let Regua::Onda { queda: limite, pregoes } = *self else { return false };
        let (mut soma, mut pico, mut queda) = (0.0, 0.0f64, 0.0f64);
        for x in h {
            soma += x.1;
            pico = pico.max(soma);
            queda = queda.max(pico - soma);
        }
        let ultimos: f64 = h.iter().rev().take(pregoes).map(|x| x.1).sum();
        queda >= limite || h.len() >= pregoes && ultimos < 0.0
    }
}

/// A lista, para quem confere de fora (`rtrader slots`): o nome e a regua de cada sinal.
pub fn lista() -> String {
    Dono::SINAIS.iter().map(|d| {
        let r = match d.ficha().map(|f| f.regua) {
            Some(Regua::Onda { queda, pregoes }) => format!("onda {queda} {pregoes}"),
            Some(Regua::Operacoes(v)) => v.iter().fold("operacoes".into(), |s, (n, x)| format!("{s} {n} {x}")),
            None => String::new(),
        };
        format!("{} {r}\n", d.nome())
    }).collect()
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn a_regua_onda_na_queda_e_nos_20_pregoes() {
        let r = Regua::Onda { queda: 3000.0, pregoes: 20 };
        let dezenove: Vec<(i64, f64)> = (0..19).map(|k| (k, -10.0)).collect();
        assert!(!r.desliga(&dezenove), "19 pregoes");
        assert!(r.desliga(&[dezenove.clone(), vec![(20, 189.9)]].concat()), "20 pregoes somando < 0");
        assert!(!r.desliga(&[dezenove, vec![(20, 190.0)]].concat()), "20 pregoes somando zero");
        let queda = vec![(1, 500.0), (2, -2000.0), (3, 100.0), (4, -1099.0)];
        assert!(!r.desliga(&queda), "queda de 2.999");
        assert!(r.desliga(&[queda, vec![(5, -1.0)]].concat()), "queda de 3.000");
        assert!(!Regua::Operacoes(&[(1, 0.0)]).desliga(&[(1, -9000.0)]), "esta quem mede e' o confronto");
    }

    #[test]
    fn a_ficha_de_cada_slot_presta() {
        for (k, d) in Dono::SINAIS.into_iter().enumerate() {
            let f = d.ficha().unwrap();
            assert_eq!(d as usize, k);
            assert!(d.nome() != "manual" && !d.nome().contains(|c: char| c == '|' || c == ',' || c.is_whitespace()), "{}", d.nome());
            assert!(f.saida.stop > 0.0 && f.saida.alvo > 0.0 && f.saida.recuo > 0.0, "{}: sem protecao propria", d.nome());
        }
        assert_eq!(lista().lines().count(), N_SINAIS);
    }
}
