//! O vocabulario do motor: o que entra no nucleo (`Evento`) e o que sai dele (`Comando`). O nucleo nao fala com a DLL,
//! com o relogio nem com o disco: recebe eventos e devolve comandos, e por isso o mesmo codigo roda na fita e ao vivo.

/// Os ms do motor: epoch em ms do instante real (a hora de Brasilia = ms - 3 h).
pub type Ms = i64;
/// A identidade de uma ordem dentro do motor. O executor guarda o id da DLL correspondente.
pub type Ref = u64;

pub const N_ATIVOS: usize = 3;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Ativo {
    Win = 0,
    Wdo = 1,
    Bit = 2,
}

impl Ativo {
    pub const TODOS: [Ativo; N_ATIVOS] = [Ativo::Win, Ativo::Wdo, Ativo::Bit];

    pub fn nome(self) -> &'static str {
        ["WIN", "WDO", "BIT"][self as usize]
    }

    /// Quanto vale um ponto em um contrato, em R$.
    pub fn reais_por_ponto(self) -> f64 {
        [0.20, 10.0, 0.01][self as usize]
    }

    /// O menor passo do preco.
    pub fn tick(self) -> f64 {
        [5.0, 0.5, 20.0][self as usize]
    }

    pub fn de(nome: &str) -> Option<Ativo> {
        Ativo::TODOS.into_iter().find(|a| nome.get(..3).is_some_and(|x| x.eq_ignore_ascii_case(a.nome())))
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lado {
    Compra,
    Venda,
}

impl Lado {
    pub fn sinal(self) -> i64 {
        if self == Lado::Compra { 1 } else { -1 }
    }
    pub fn f(self) -> f64 {
        self.sinal() as f64
    }
    pub fn oposto(self) -> Lado {
        if self == Lado::Compra { Lado::Venda } else { Lado::Compra }
    }
    pub fn de(q: i64) -> Lado {
        if q >= 0 { Lado::Compra } else { Lado::Venda }
    }
}

/// O tipo do negocio que a bolsa manda: o leilao.
pub const TT_LEILAO: i32 = 4;

#[derive(Clone, Copy, Debug, Default)]
pub struct Negocio {
    pub ms: Ms,
    pub preco: f64,
    pub qtd: i64,
    pub tipo: i32,
    pub comprador: i32,
    pub vendedor: i32,
}

/// O que a corretora diz de uma ordem nossa, sempre o acumulado (repetir o mesmo aviso nao muda nada).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Situacao {
    pub executada: i64,
    /// o preco medio do que ja' executou
    pub medio: f64,
    pub estado: EstadoOrdem,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EstadoOrdem {
    /// no livro ou a caminho: ainda pode executar
    Viva,
    Executada,
    Cancelada,
    Recusada,
}

impl EstadoOrdem {
    pub fn final_(self) -> bool {
        self != EstadoOrdem::Viva
    }
}

pub use crate::slots::{Dono, N_DONOS, N_SINAIS};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Motivo {
    Stop,
    Alvo,
    Trailing,
    Piso,
    Zeragem,
    /// acabou o tempo que o sinal da' a' operacao
    Prazo,
    Operador,
    MetaDoDia,
    PerdaDoDia,
    /// a perda chegou ao fundo (metade do capital): nenhuma suspensao de trava a segura
    Liquidacao,
    /// a gestao de risco da conta: perdas seguidas, a queda desde o pico do dia ou o teto de perda em R$
    Gestao,
    /// posicao que ninguem pediu (sobra de uma corrida entre ordens)
    Residuo,
    /// o motor subiu de novo com a posicao do sinal aberta
    Reinicio,
}

/// O que pode acontecer com o motor.
#[derive(Clone, Debug)]
pub enum Evento {
    Negocio(Ativo, Negocio),
    /// melhor compra e melhor venda do livro
    Topo(Ativo, f64, f64),
    /// um aviso (ou uma consulta) de uma ordem nossa
    Ordem(Ref, Situacao),
    /// a corretora respondeu ao pedido de cancelar (`false` = recusado: tenta de novo)
    Cancelamento(Ref, bool),
    /// a corretora respondeu ao pedido de alterar
    Alteracao(Ref, bool),
    /// a recusa de uma alteracao chegou depois de ela valer como feita: a ordem tem isto na bolsa (quantidade, preco, disparo)
    NaBolsa(Ref, i64, f64, f64),
    /// uma ordem que nao e' do motor (Desktop, celular) executou isto agora
    Fora(Ativo, Lado, i64, f64),
    /// a posicao liquida que a corretora mostra no ativo, com o preco medio
    Posicao(Ativo, i64, f64),
    /// o ativo entrou (`true`) ou saiu de um leilao
    Leilao(Ativo, bool),
    /// so' o relogio andou
    Tempo,
}

/// O que o motor manda fazer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Comando {
    Mercado { r: Ref, ativo: Ativo, lado: Lado, qtd: i64 },
    Limite { r: Ref, ativo: Ativo, lado: Lado, qtd: i64, preco: f64 },
    /// dispara em `disparo` e vira limite em `limite`
    Stop { r: Ref, ativo: Ativo, lado: Lado, qtd: i64, disparo: f64, limite: f64 },
    /// `disparo` = 0 numa ordem limite
    Alterar { r: Ref, qtd: i64, preco: f64, disparo: f64 },
    Cancelar { r: Ref },
    /// pergunta a' corretora o estado de uma ordem que ficou calada
    Consultar { r: Ref },
}
