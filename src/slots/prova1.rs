//! O 1o sinal de prova: regua por operacao, opera no dia da troca de contrato, sem trailing que segue.
//! So' existe na compilacao de teste (`cfg(test)` ou a opcao `ensaio`): nunca vai ao programa que opera.

use crate::gestao::Receita;
use crate::slots::{Ficha, Marcado, Regua};

/// O negocio com esta quantidade e' o pedido de entrada dele: comprado no lado do comprador, vendido no do vendedor.
pub const MARCA: i64 = 777_001;

pub static FICHA: Ficha = Ficha {
    saida: Receita { stop: 0.10, alvo: 0.05, gatilho: 0.025, recuo: 0.025, segue: None },
    regua: Regua::Operacoes(&[(60, -120.01), (250, 0.0)]),
    na_troca: true,
    novo: |_| Box::new(Marcado(MARCA)),
};
