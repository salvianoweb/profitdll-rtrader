//! O 2o sinal de prova: regua de onda, fora do dia da troca, com o trailing que segue. O nome tem versao, como `antigo1a05` tinha.
//! So' existe na compilacao de teste (`cfg(test)` ou a opcao `ensaio`): nunca vai ao programa que opera.

use crate::gestao::Receita;
use crate::slots::{Ficha, Marcado, Regua};

/// O negocio com esta quantidade e' o pedido de entrada dele: comprado no lado do comprador, vendido no do vendedor.
pub const MARCA: i64 = 777_002;

pub static FICHA: Ficha = Ficha {
    saida: Receita { stop: 0.20, alvo: 0.50, gatilho: 0.25, recuo: 0.25, segue: Some(0.35) },
    regua: Regua::Onda { queda: 3000.0, pregoes: 20 },
    na_troca: false,
    novo: |_| Box::new(Marcado(MARCA)),
};
