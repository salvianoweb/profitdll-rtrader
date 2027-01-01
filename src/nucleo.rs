//! O motor inteiro numa peca so', sem DLL, sem relogio e sem disco: recebe um evento, devolve comandos. Uma unica thread o
//! chama, e so' ele pede ordem. O mesmo codigo roda na fita gravada e ao vivo.

use crate::ajustes::Ajustes;
use crate::gestao::{Plano, Protecoes, ZERAGEM_S};
use crate::mesa::{Cx, Fato, Herdada, Mesa, Ns, Papel};
use crate::relogio::{aaaammdd, dia_de, segundo_do_dia};
use crate::sinais::{Preparo, Resumo, Sinais, Sinal};
use crate::tipos::*;
use std::collections::VecDeque;

const MS: Ns = 1_000_000;
const S: Ns = 1_000 * MS;
/// Um sinal vale 60 s; por dia, ate' 3 operacoes de cada sinal, e ele para na primeira que deixar o dia dele positivo.
const SINAL_VALE_MS: Ms = 60_000;
const OPS_DIA: i64 = 3;
/// O dia so' vale para o sinal se a fita comecou no leilao de abertura (ou antes das 09:05).
const DIA_VALIDO_ATE_S: i64 = 9 * 3600 + 5 * 60;
/// O negocio que libera a entrada depois de um leilao, e o que decide a de um sinal, tem de ter menos que isto.
const FRESCO: Ns = 5 * S;
const NUNCA: Ns = i64::MIN / 2;
/// Com o ultimo negocio mais velho que isto, quem decide e' o livro.
pub const VELHO: Ns = 500 * MS;
/// Uma entrada colada no livro que nao executou inteira neste tempo e' cancelada.
const COLADA: Ns = 2 * S;
/// A ordem contraria com preco limite que o motor nao sabe cumprir: recusa, em vez de sair a mercado.
pub const SO_FECHA: &str = "a limite so' fecha a posicao inteira, sem hora_saida; para reduzir ou virar, mande a mercado";

/// Um pedido do operador esperando a vez (um por ativo: o novo substitui o que ainda nao saiu).
#[derive(Clone, Copy, Debug)]
pub struct OrdemManual {
    pub lado: Lado,
    pub qtd: i64,
    /// 0 = a mercado
    pub preco: f64,
    pub protecoes: Protecoes,
    /// nao sai antes de `desde` nem depois de `ate`
    pub desde: Ns,
    pub ate: Ns,
    /// a ordem a limite sai do livro nesta hora
    pub expira: Ns,
    pub espera: &'static str,
}

/// `n` ordens de `qtd`, uma por negocio do ativo.
#[derive(Clone, Copy, Debug)]
pub struct Rajada {
    pub n: i64,
    pub lado: Lado,
    pub qtd: i64,
    /// compra, vende, compra...
    pub alternar: bool,
    pub pos_max: i64,
    pub ate: Ns,
    pub feitas: i64,
    /// os negocios estao chegando atrasados: espera o preco atual (e ja' avisou)
    pub esperando: bool,
}

/// Quanto se pode perder e ganhar no dia, em R$ (infinito = sem limite).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Limite {
    pub perda: f64,
    pub meta: f64,
}
const SEM_LIMITE: Limite = Limite { perda: f64::INFINITY, meta: f64::INFINITY };

/// A compra de 1 a R$ 0,01 mandada cedo: a corretora a recusa e a DLL ja' fica com o caminho do ativo criado.
#[derive(Clone, Copy, Debug)]
struct Caminho {
    r: Ref,
    ativo: Ativo,
    /// quando pedir o cancelamento, se ela ainda estiver viva
    cancela: Ns,
}

/// Uma ordem de sinal que espera a execucao aparecer na fita, para medir o atraso pela hora da bolsa.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DoSinal {
    pub r: Ref,
    pub dono: Dono,
    pub papel: Papel,
    pub ativo: Ativo,
    pub lado: Lado,
    /// a hora da bolsa do negocio que fez o motor decidir
    pub ms: Ms,
}

/// O operador mandou encerrar ou trocar de conta: ate' la' nada abre, e quem cuida do processo espera nao sobrar ordem viva
/// (nem posicao, se ele nao disse que ela fica).
#[derive(Clone, Debug, PartialEq)]
pub struct Depois {
    pub codigo: i32,
    pub conta: Option<String>,
    pub motivo: String,
    pub com_posicao: bool,
    pub ate: Ns,
    /// ja' foi entregue a quem cuida do processo
    pub indo: bool,
}

pub struct Nucleo {
    pub aj: Ajustes,
    pub mesas: [Mesa; N_ATIVOS],

    // o que o operador liga, desliga e limita, por dono (os sinais e o operador) e por ativo
    pub ligado: [bool; N_DONOS],
    /// a janela de entrada de cada dono, em segundos do dia
    pub janela: [(i64, i64); N_DONOS],
    pub limite_dono: [Limite; N_DONOS],
    pub limite_ativo: [Limite; N_ATIVOS],
    pub protecoes: [Protecoes; N_DONOS],
    pub qtd: [i64; N_SINAIS],
    pub zeragem: [Option<i64>; N_ATIVOS],
    pub ativo_travado: [bool; N_ATIVOS],
    /// a conta travada e por que
    pub trava: Option<Motivo>,
    pub depois: Option<Depois>,
    /// ate' quando as travas de PERDA estao suspensas (a conta, cada ativo)
    pub sem_perda: Ns,
    pub sem_perda_ativo: [Ns; N_ATIVOS],
    /// a agenda do dia: (segundo do dia, estrelas)
    pub noticias: Vec<(i64, i64)>,
    /// (dia, resultado) dos pregoes anteriores: a perda da semana e a do mes contam a partir deles
    pub dias: Vec<(i64, f64)>,
    /// o mesmo, de cada sinal, so' os pregoes em que ele operou: a regua ONDA
    pub historia: [Vec<(i64, f64)>; N_SINAIS],
    /// o sinal que a regua desligou; so' o operador religa
    pub reprovado: [bool; N_SINAIS],

    pub fila: [Option<OrdemManual>; N_ATIVOS],
    pub rajada: [Option<Rajada>; N_ATIVOS],
    /// as ordens de sinal deste evento (quem mede o atraso as recolhe)
    pub do_sinal: Vec<DoSinal>,

    // os sinais
    preparo: Preparo,
    preparo_dia: i64,
    calculo: Option<Sinais>,
    dia: i64,
    /// de que dia sao as contas (o resultado, o ganho de cada dono, as operacoes): o WDO e o BIT abrem antes do WIN
    pub contas_de: i64,
    pub dia_vale: bool,
    fila_sinais: VecDeque<Sinal>,
    novos: Vec<Sinal>,
    pub ops: [i64; N_SINAIS],
    ultima_entrada: [Ms; N_SINAIS],
    /// o que barrou o sinal de cada dono que ainda esta' na fila
    barrado: [Option<&'static str>; N_SINAIS],
    /// o resultado do dia ja' realizado de cada dono, com as taxas
    pub ganho: [f64; N_DONOS],

    // o que se sabe do mercado e das ordens
    /// a maior hora da bolsa vista em cada ativo
    hora: [Ms; N_ATIVOS],
    /// a hora do ultimo negocio recebido do WIN, mesmo fora de ordem
    ms_do_evento: Ms,
    /// ate' que hora a fita do WIN ja' chegou: a do negocio mais novo, sem passar da hora em que ele chegou
    fita: Ms,
    leilao: [bool; N_ATIVOS],
    /// quando ele comecou; e, com ele ligado, quando chegou o 1o negocio comum e quantos foram
    leilao_em: [Ns; N_ATIVOS],
    comuns: [(Ns, u32); N_ATIVOS],
    /// depois do leilao: ate' ver negocio ou livro fresco, nada abre
    espera_fresco: [bool; N_ATIVOS],
    ordens_no_minuto: VecDeque<Ns>,
    ultima_ordem: [Ns; N_ATIVOS],
    pub avisou_perda: bool,
    pub nivel_disparado: Option<f64>,
    /// o maior resultado do dia e as operacoes perdidas em seguida
    pub pico: f64,
    pub seguidas: i64,
    caminhos: Vec<Caminho>,
    prox: Ref,
}

impl Nucleo {
    pub fn novo(aj: Ajustes) -> Nucleo {
        Nucleo {
            aj, mesas: Ativo::TODOS.map(Mesa::nova), ligado: [true; N_DONOS], janela: [(0, 86_400); N_DONOS],
            limite_dono: [SEM_LIMITE; N_DONOS],
            limite_ativo: [SEM_LIMITE; 3], protecoes: [Protecoes::default(); N_DONOS], qtd: [1; N_SINAIS],
            zeragem: [Some(18 * 3600 + 600), Some(18 * 3600 + 600), Some(19 * 3600 + 3000)], ativo_travado: [false; 3],
            trava: None, depois: None, sem_perda: NUNCA, sem_perda_ativo: [NUNCA; 3], noticias: Vec::new(), dias: Vec::new(),
            historia: Default::default(), reprovado: [false; N_SINAIS],
            fila: [None; 3], rajada: [None; 3], do_sinal: Vec::with_capacity(4), preparo: Preparo::default(), preparo_dia: 0,
            calculo: None, dia: 0, contas_de: 0, dia_vale: false, fila_sinais: VecDeque::with_capacity(16), novos: Vec::with_capacity(8),
            ops: [0; N_SINAIS], ultima_entrada: [0; N_SINAIS], barrado: [None; N_SINAIS], ganho: [0.0; N_DONOS], hora: [0; 3], ms_do_evento: 0, fita: 0, leilao: [false; 3], leilao_em: [0; 3], comuns: [(0, 0); 3], espera_fresco: [false; 3],
            ordens_no_minuto: VecDeque::with_capacity(64), ultima_ordem: [NUNCA; 3], avisou_perda: false, nivel_disparado: None,
            pico: 0.0, seguidas: 0,
            caminhos: Vec::new(), prox: 1,
        }
    }

    /// O preparo da manha dos sinais, para o dia `dia` (`relogio::dia_de`).
    pub fn preparar(&mut self, dia: i64, p: Preparo) {
        if let (true, Some(c)) = (self.dia == dia, self.calculo.as_mut()) {
            c.preparar(p.clone());
        }
        (self.preparo, self.preparo_dia) = (p, dia);
    }
    pub fn preparo(&self) -> &Preparo {
        &self.preparo
    }
    /// O resumo do pregao para o preparo dos proximos; so' de um pregao visto desde o comeco.
    pub fn resumo(&self) -> Option<Resumo> {
        self.calculo.as_ref().filter(|_| self.dia_vale).and_then(Sinais::resumo)
    }

    /// A primeira identidade livre (no reinicio, para nunca repetir a de uma ordem de antes).
    pub fn comecar_em(&mut self, r: Ref) {
        self.prox = self.prox.max(r);
    }

    /// Uma ordem nossa de antes, ainda viva na corretora. Devolve a identidade que ela tem agora.
    pub fn herdar(&mut self, agora: Ns, h: &Herdada) -> Ref {
        let r = self.prox;
        self.prox += 1;
        self.mesas[h.ativo as usize].herdar(agora, r, h);
        r
    }

    /// Nenhuma ordem viva nem esperando; e nenhuma posicao, se `sem_posicao`.
    pub fn quieto(&self, sem_posicao: bool) -> bool {
        self.caminhos.is_empty() && self.fila.iter().all(Option::is_none) && self.rajada.iter().all(Option::is_none)
            && self.mesas.iter().all(|m| m.vivas().next().is_none() && !m.saindo() && !(sem_posicao && m.posicao != 0))
    }

    /// Este nucleo e' de outra conta: traz do `velho` o que e' do mercado e dos sinais (a fita de hoje nao se perde). A posicao, o
    /// resultado, os limites e as travas ficam os daqui.
    pub fn mercado_de(&mut self, velho: &mut Nucleo) {
        std::mem::swap(&mut self.calculo, &mut velho.calculo);
        (self.preparo, self.preparo_dia) = (std::mem::take(&mut velho.preparo), velho.preparo_dia);
        (self.dia, self.dia_vale, self.hora, self.ms_do_evento, self.fita) = (velho.dia, velho.dia_vale, velho.hora, velho.ms_do_evento, velho.fita);
        (self.leilao, self.espera_fresco, self.prox) = (velho.leilao, velho.espera_fresco, self.prox.max(velho.prox));
        self.noticias = std::mem::take(&mut velho.noticias);
        for (m, v) in self.mesas.iter_mut().zip(&velho.mesas) {
            (m.ultimo, m.hora, m.bid, m.ask, m.topo_em) = (v.ultimo, v.hora, v.bid, v.ask, v.topo_em);
            (m.sem_servidor, m.voltou) = (v.sem_servidor, v.voltou);
        }
    }

    /// O resultado do dia, sem as taxas, com a posicao aberta.
    pub fn resultado(&self) -> f64 {
        self.mesas.iter().map(|m| m.resultado(self.aj.custo[m.ativo as usize])).sum()
    }

    /// O resultado do dia que fecha tudo na perda: o mais perto entre o dia, a semana e o mes.
    pub fn nivel_perda(&self) -> Option<f64> {
        let ate = |max: f64, junto: fn(i64) -> i64| {
            let hoje = self.dia.max(self.contas_de); // antes do 1o negocio do WIN, o dia e' o das contas
            let antes = || self.dias.iter().filter(|d| d.0 < hoje && junto(d.0) == junto(hoje)).map(|d| d.1).sum::<f64>();
            (max > 0.0).then(|| -max - antes())
        };
        // o dia 0 (01/01/1970) foi uma quinta: a semana comeca na segunda
        [self.aj.nivel_perda(), ate(self.aj.perda_max_semana, |d| (d + 3).div_euclid(7)),
         ate(self.aj.perda_max_mes, |d| aaaammdd(d) / 100)].into_iter().flatten().reduce(f64::max)
    }

    /// Alguma coisa espera resposta: quem chama manda `Evento::Tempo` a cada poucos ms.
    pub fn urgente(&self) -> bool {
        !self.caminhos.is_empty() || self.fila.iter().any(Option::is_some) || self.mesas.iter().any(Mesa::urgente)
    }

    // ------------------------------------------------------------------------------------------------ os eventos
    pub fn evento(&mut self, agora: Ns, ev: &Evento, out: &mut Vec<Comando>, fatos: &mut Vec<Fato>) {
        let antes = fatos.len();
        let mut ativo = None;
        let mut dobra = false;
        macro_rules! mesa {
            ($a:expr, $m:ident, $cx:ident, $corpo:expr) => {{
                let mut $cx = Cx { agora, prox: &mut self.prox, aj: &self.aj, out: &mut *out, fatos: &mut *fatos };
                let $m = &mut self.mesas[$a as usize];
                $corpo
            }};
        }
        match ev {
            Evento::Negocio(a, n) => {
                let i = *a as usize;
                ativo = Some(*a);
                // uma hora errada, muito adiante do relogio, nao vira a maior: zeraria e barraria o ativo o dia todo
                if n.ms <= agora / MS + 600_000 {
                    self.hora[i] = self.hora[i].max(n.ms);
                    if *a == Ativo::Win {
                        self.fita = self.fita.max(n.ms.min(agora / MS));
                    }
                }
                if *a == Ativo::Win {
                    self.ms_do_evento = n.ms;
                    self.negocio_do_sinal(agora, n, fatos);
                }
                if self.leilao[i] && n.tipo != TT_LEILAO && self.leilao_sem_fim(agora, i, n.ms) {
                    (self.leilao[i], self.espera_fresco[i]) = (false, true);
                    fatos.push(Fato::Aviso { ativo: *a, texto: "a bolsa negocia ha' 1 min e ninguem avisou o fim do leilao: vale o que a fita mostra" });
                    mesa!(*a, m, cx, m.tentar_de_novo(&mut cx));
                }
                if self.espera_fresco[i] && n.tipo != TT_LEILAO && agora - n.ms * MS < FRESCO {
                    self.espera_fresco[i] = false;
                }
                // o prazo e a zeragem dos sinais contam pelo relogio deles
                let hora = self.calculo.as_ref().filter(|_| *a == Ativo::Win).map_or(self.hora[i], Sinais::relogio);
                dobra = mesa!(*a, m, cx, m.negocio(&mut cx, n, hora));
            }
            Evento::Topo(a, bid, ask) => {
                let i = *a as usize;
                (self.mesas[i].bid, self.mesas[i].ask) = (*bid, *ask);
                if self.espera_fresco[i] && *bid > 0.0 && *bid < *ask {
                    self.espera_fresco[i] = false;
                }
                self.mesas[i].topo_em = agora;
                if self.mesas[i].posicao != 0 && agora - self.hora[i] * MS > VELHO {
                    ativo = Some(*a);
                    mesa!(*a, m, cx, m.livro(&mut cx));
                } else if self.fila[i].is_none() {
                    return; // o caminho comum do livro
                }
            }
            Evento::Leilao(a, sim) => {
                let i = *a as usize;
                let acabou = self.leilao[i] && !sim;
                self.espera_fresco[i] |= acabou;
                self.leilao[i] = *sim;
                (self.leilao_em[i], self.comuns[i]) = (agora, (0, 0));
                if acabou {
                    mesa!(*a, m, cx, m.tentar_de_novo(&mut cx)); // o que o leilao recusou vai agora
                }
            }
            Evento::Ordem(r, s) => {
                if !self.caminho(*r, s, fatos) {
                    ativo = Ativo::TODOS.into_iter().find(|&a| mesa!(a, m, cx, m.ordem(&mut cx, *r, *s)));
                }
            }
            Evento::Cancelamento(r, ok) => {
                ativo = Ativo::TODOS.into_iter().find(|&a| mesa!(a, m, cx, m.cancelamento(&mut cx, *r, *ok)));
            }
            Evento::Alteracao(r, ok) => {
                ativo = Ativo::TODOS.into_iter().find(|&a| mesa!(a, m, cx, m.alteracao(&mut cx, *r, *ok)));
            }
            Evento::NaBolsa(r, qtd, preco, disparo) => {
                ativo = Ativo::TODOS.into_iter().find(|&a| mesa!(a, m, cx, m.na_bolsa(&mut cx, *r, *qtd, *preco, *disparo)));
            }
            Evento::Fora(a, lado, qtd, preco) => {
                ativo = Some(*a);
                mesa!(*a, m, cx, m.fora(&mut cx, *lado, *qtd, *preco));
            }
            Evento::Posicao(a, q, medio) => {
                ativo = Some(*a);
                mesa!(*a, m, cx, m.corretora(&mut cx, *q, *medio, self.leilao[*a as usize]));
            }
            Evento::Tempo => {
                for a in Ativo::TODOS {
                    mesa!(a, m, cx, m.reconciliar(&mut cx));
                    self.zerar_na_hora(agora, a, out, fatos);
                }
                self.cuidar_dos_caminhos(agora, out);
                if self.sem_perda != NUNCA && agora >= self.sem_perda {
                    self.sem_perda = NUNCA; // a suspensao acabou: a trava volta ja', tambem sem posicao aberta
                    self.vigiar_a_conta(agora, out, fatos);
                }
            }
        }
        self.contabilizar(antes, fatos);
        if fatos.len() > antes || ativo.is_some_and(|a| self.mesas[a as usize].posicao != 0) {
            if let Some(a) = ativo {
                self.zerar_na_hora(agora, a, out, fatos);
                self.vigiar_o_ativo(agora, a, out, fatos);
            }
            self.vigiar_a_conta(agora, out, fatos);
        }
        // O negocio que atingiu um limite ja' conta. So' depois das travas se aumenta a exposicao.
        if dobra {
            self.dobrar(agora, out, fatos);
        }
        if let Evento::Negocio(a, n) = ev {
            if self.rajada[*a as usize].is_some() {
                // o preco dele ja' passou: chegou tarde, ou depois de um mais novo
                let velho = agora - n.ms * MS > VELHO || n.ms < self.hora[*a as usize];
                self.passo_da_rajada(agora, *a, velho, out, fatos);
            }
        }
        if !self.fila_sinais.is_empty() {
            self.decidir(agora, out, fatos);
        }
        if self.fila.iter().any(Option::is_some) {
            self.atender_o_operador(agora, out, fatos);
        }
    }

    /// Um negocio comum com o leilao ligado. O aviso do fim se perdeu quando ha' 1 min que eles chegam, e ja' sao 50.
    fn leilao_sem_fim(&mut self, agora: Ns, i: usize, ms: Ms) -> bool {
        if ms * MS < self.leilao_em[i] + 5 * S {
            return false; // de antes do leilao, atrasado
        }
        let (desde, quantos) = &mut self.comuns[i];
        if *quantos == 0 {
            *desde = agora;
        }
        *quantos += 1;
        *quantos >= 50 && agora - *desde >= 60 * S
    }

    /// Chama a mesa de um ativo fora do laco dos eventos (os comandos do operador).
    pub fn na_mesa<R>(&mut self, agora: Ns, a: Ativo, out: &mut Vec<Comando>, fatos: &mut Vec<Fato>,
                      f: impl FnOnce(&mut Mesa, &mut Cx) -> R) -> R {
        let antes = fatos.len();
        let r = f(&mut self.mesas[a as usize], &mut Cx { agora, prox: &mut self.prox, aj: &self.aj, out, fatos });
        self.contabilizar(antes, fatos);
        r
    }

    /// O que os fatos deste evento mudam nas contas de cada dono.
    fn contabilizar(&mut self, antes: usize, fatos: &[Fato]) {
        for f in &fatos[antes..] {
            match *f {
                Fato::Executou { ativo: Ativo::Win, papel: Papel::Entrada, .. } => {
                    if let Some(d) = self.mesas[Ativo::Win as usize].dono.filter(|d| d.sinal()) {
                        self.ultima_entrada[d as usize] = self.hora[Ativo::Win as usize];
                    }
                }
                Fato::Fechou { ativo, dono, reais, contratos, .. } => {
                    let x = reais - self.aj.custo[ativo as usize] * contratos as f64;
                    self.ganho[dono.unwrap_or(Dono::Manual) as usize] += x;
                    self.seguidas = if x < 0.0 { self.seguidas + 1 } else { 0 };
                }
                _ => {}
            }
        }
    }

    // ------------------------------------------------------------------------------------------------ os sinais
    fn negocio_do_sinal(&mut self, agora: Ns, n: &Negocio, fatos: &mut Vec<Fato>) {
        let dia = dia_de(n.ms);
        if dia < self.dia.max(self.preparo_dia) {
            return; // na subida a DLL entrega o ultimo negocio do pregao anterior
        }
        if dia > self.dia {
            if dia > dia_de(agora / MS) {
                return; // a data de um dia que ainda nao chegou
            }
            self.virar_o_dia(dia, n, fatos);
        }
        let Some(c) = &mut self.calculo else { return };
        c.negocio(n, &mut self.novos);
        if self.novos.is_empty() {
            return;
        }
        let (vale, parada) = (self.dia_vale && !c.faltou(), self.parada(agora));
        for s in self.novos.drain(..).filter(|_| vale) {
            if parada {
                fatos.push(Fato::Barrado { ativo: Ativo::Win, dono: s.dono, lado: s.lado, ms: s.ms, motivo: "a fita chegou 5 s ou mais atrasada" });
            } else {
                self.fila_sinais.push_back(s);
            }
        }
    }

    /// A fita do WIN parou ou chega atrasada: nem o negocio mais novo e' de agora, e os sinais caem. O WDO e o BIT nao a renovam.
    fn parada(&self, agora: Ns) -> bool {
        agora - self.fita * MS >= FRESCO
    }

    /// O ultimo negocio do WIN tem a hora errada (atrasado, fora de ordem ou adiante demais): o preco dele nao decide entrada nem
    /// dobra. Com a fita em dia, o sinal da fila espera o negocio seguinte.
    fn atrasada(&self, agora: Ns) -> bool {
        let idade = agora - self.ms_do_evento * MS;
        idade >= FRESCO || idade < -600 * S
    }

    /// O pregao de hoje ja' passou por este motor?
    pub fn comecou(&self) -> bool {
        self.dia != 0
    }
    pub fn dia(&self) -> i64 {
        self.dia
    }

    /// Faltou um pedaco da fita: os sinais nao operam mais hoje, como no reinicio. O relogio deles segue, para a posicao aberta.
    pub fn conferir_a_fita(&mut self, fatos: &mut Vec<Fato>) {
        if self.dia_vale && self.calculo.as_ref().is_some_and(Sinais::faltou) {
            self.dia_vale = false;
            avisar_dos_sinais(fatos, "faltaram 2 min ou mais da fita: os sinais nao operam mais hoje");
        }
    }

    /// O motor subiu de novo no meio do pregao: a fita de hoje esta' incompleta e os sinais nao operam.
    pub fn dia_perdido(&mut self, dia: i64, fatos: &mut Vec<Fato>) {
        (self.dia, self.dia_vale, self.calculo) = (dia, false, None);
        avisar_dos_sinais(fatos, "reinicio no meio do pregao: os sinais nao operam mais hoje");
    }

    fn virar_o_dia(&mut self, dia: i64, n: &Negocio, fatos: &mut Vec<Fato>) {
        if self.dia != 0 {
            self.dias.push((self.dia, self.resultado()));
            self.trava = None;
            for d in Dono::SINAIS {
                if self.ops[d as usize] > 0 {
                    self.historia[d as usize].push((self.dia, self.ganho[d as usize]));
                }
            }
        }
        self.passar_a_regua(fatos);
        self.dia = dia;
        self.dia_vale = n.tipo == TT_LEILAO || segundo_do_dia(n.ms) < DIA_VALIDO_ATE_S;
        let p = if self.preparo_dia == dia { self.preparo.clone() } else { Preparo::default() };
        if !self.dia_vale {
            avisar_dos_sinais(fatos, "a fita nao comecou no leilao: os sinais nao operam hoje");
        } else if !p.pronto() {
            avisar_dos_sinais(fatos, "o preparo dos sinais nao chegou: eles nao operam ate' chegar");
        }
        self.calculo = Some(Sinais::novo(n.ms, p));
        self.fila_sinais.clear();
        self.ultima_entrada = [0; N_SINAIS];
        // o que se fez hoje antes de o WIN abrir ja' esta' nas contas
        if std::mem::replace(&mut self.contas_de, dia) != dia {
            (self.ops, self.ganho) = ([0; N_SINAIS], [0.0; N_DONOS]);
            for m in &mut self.mesas {
                m.novo_dia();
            }
            (self.avisou_perda, self.nivel_disparado, self.pico, self.seguidas) = (false, None, 0.0, 0);
        }
    }

    /// A regua de cada sinal, entre um pregao e outro.
    pub fn passar_a_regua(&mut self, fatos: &mut Vec<Fato>) {
        for d in Dono::SINAIS {
            let i = d as usize;
            if !self.reprovado[i] && d.ficha().is_some_and(|f| f.regua.desliga(&self.historia[i])) {
                self.reprovado[i] = true;
                fatos.push(Fato::Aviso { ativo: Ativo::Win, texto: d.reprovado() });
            }
        }
    }

    /// O operador religou um sinal que a regua tinha desligado: a conta dela recomeca.
    pub fn religar(&mut self, d: Dono) {
        if d.sinal() && std::mem::take(&mut self.reprovado[d as usize]) {
            self.historia[d as usize].clear();
        }
    }

    /// O 1o sinal da fila que pode entrar entra. O WIN e' de um por vez: quem abriu primeiro segura, e o outro espera a vez
    /// enquanto valer.
    fn decidir(&mut self, agora: Ns, out: &mut Vec<Comando>, fatos: &mut Vec<Fato>) {
        let relogio = self.calculo.as_ref().map_or(0, Sinais::relogio);
        // Um aviso de execucao tambem pode liberar o WIN, sem um novo negocio.
        let parada = self.parada(agora);
        let mut fila = std::mem::take(&mut self.fila_sinais);
        fila.retain(|s| {
            let i = s.dono as usize;
            let motivo = if s.ms <= self.ultima_entrada[i] {
                "e' de antes da ultima entrada dele"
            } else if !self.ligado[i] {
                "o sinal esta' desligado"
            } else if self.ops[i] >= OPS_DIA {
                "ja' fez as operacoes do dia"
            } else if self.ops[i] != 0 && self.ganho[i] > 0.0 {
                "ja' ganhou hoje"
            } else if parada {
                "a fita do WIN esta' atrasada ou com hora invalida"
            } else if relogio - s.ms > SINAL_VALE_MS || agora / MS - s.ms > SINAL_VALE_MS {
                self.barrado[i].take().unwrap_or("passou de 60 s")
            } else if relogio > s.decisao && segundo_do_dia(relogio) >= ZERAGEM_S {
                "a hora de zerar os sinais ja' passou" // esperou a vez alem dela: entraria para sair no negocio seguinte
            } else {
                return true;
            };
            fatos.push(Fato::Barrado { ativo: Ativo::Win, dono: s.dono, lado: s.lado, ms: s.ms, motivo });
            false
        });
        if self.atrasada(agora) {
            self.fila_sinais = fila;
            return;
        }
        let livre = self.mesas[Ativo::Win as usize].livre();
        let mut vai = None;
        for (k, s) in fila.iter().enumerate() {
            let i = s.dono as usize;
            let pode = if livre { self.pode_abrir(agora, s.dono, Ativo::Win, self.qtd[i]) } else { Err("o WIN estava ocupado por outra operacao") };
            self.barrado[i] = pode.err();
            if pode.is_ok() {
                vai = Some(k);
                break;
            }
        }
        let s = vai.and_then(|k| fila.remove(k));
        self.fila_sinais = fila;
        let Some(s) = s else { return };
        let i = s.dono as usize;
        self.ops[i] += 1;
        let (qtd, ms, p) = (self.qtd[i], self.ms_do_evento, self.protecoes[i]);
        let plano = Plano { u: self.preparo.u, prazo: s.prazo, antes: self.ganho[i] };
        let colado = self.colado(agora, Ativo::Win, s.lado);
        let mut cx = Cx { agora, prox: &mut self.prox, aj: &self.aj, out, fatos };
        let m = &mut self.mesas[Ativo::Win as usize];
        m.plano = plano;
        let r = m.entrar(&mut cx, s.dono, s.lado, qtd, colado);
        if colado > 0.0 {
            m.expira(r, agora + COLADA);
        }
        if !p.vazia() {
            m.manual.definir(p, ms);
        }
        self.do_sinal.push(DoSinal { r, dono: s.dono, papel: Papel::Entrada, ativo: Ativo::Win, lado: s.lado, ms });
        self.contar_ordem(agora, Ativo::Win);
    }

    fn dobrar(&mut self, agora: Ns, out: &mut Vec<Comando>, fatos: &mut Vec<Fato>) {
        let m = &self.mesas[Ativo::Win as usize];
        let (Some(op), Some(dono)) = (m.op, m.dono) else { return };
        if self.atrasada(agora) || self.pode_abrir(agora, dono, Ativo::Win, op.lote).is_err() {
            return;
        }
        let r = self.prox;
        let mut cx = Cx { agora, prox: &mut self.prox, aj: &self.aj, out, fatos };
        self.mesas[Ativo::Win as usize].dobrar(&mut cx);
        if self.prox > r {
            let ms = self.ms_do_evento;
            self.do_sinal.push(DoSinal { r, dono, papel: Papel::Dobra, ativo: Ativo::Win, lado: op.lado, ms });
            self.contar_ordem(agora, Ativo::Win);
        }
    }

    // ------------------------------------------------------------------------------------------------ o risco
    fn contar_ordem(&mut self, agora: Ns, a: Ativo) {
        self.ultima_ordem[a as usize] = agora;
        self.ordens_no_minuto.push_back(agora);
    }

    fn segundo(&self, agora: Ns, a: Ativo) -> i64 {
        segundo_do_dia(self.hora[a as usize].max(agora / MS))
    }

    /// Cada limite de entrada, na ordem: (nome, esta' livre, o motivo). O `pode_abrir` e o `checar_limites` leem daqui.
    pub fn limites(&mut self, agora: Ns, dono: Dono, a: Ativo, qtd: i64) -> [(&'static str, bool, &'static str); 15] {
        let i = a as usize;
        let s = self.segundo(agora, a);
        let hhmm = s / 3600 * 100 + s / 60 % 60;
        let m = &self.mesas[i];
        let (aj, d) = (&self.aj, dono as usize);
        let teto = aj.teto_contratos[i];
        let margem = |m: &Mesa| m.exposicao() as f64 * aj.margem_contrato[m.ativo as usize];
        let usada: f64 = self.mesas.iter().map(margem).sum();
        let cabe = qtd as f64 * aj.margem_contrato[i] <= aj.capital_alocado + self.resultado().min(0.0) - usada;
        let ignora = dono == Dono::Manual && aj.manual_ignora_risco;
        let todos: i64 = self.mesas.iter().map(Mesa::exposicao).sum();
        let ate = |teto: i64, tem: i64| teto <= 0 || tem + qtd <= teto;
        let da_conta = ate(aj.limite_contratos_individual, m.exposicao()) && ate(aj.limite_contratos_total, todos);
        let dentro = |x: f64, l: Limite, livre: bool| (x > -l.perda || livre) && x < l.meta;
        let do_dono = self.ganho[d] + if aj.perda_dia_inclui_flutuante && m.dono == Some(dono) { m.flutuante() } else { 0.0 };
        let sem_perda = agora < self.sem_perda || agora < self.sem_perda_ativo[i];
        while self.ordens_no_minuto.front().is_some_and(|t| agora - t >= 60 * S) {
            self.ordens_no_minuto.pop_front();
        }
        let perto = |&(h, estrelas): &(i64, i64)| {
            let d = (s - h) as f64 / 60.0;
            estrelas >= aj.noticia_bloqueio_estrelas && d >= -aj.noticia_bloqueio_antes_min && d <= aj.noticia_bloqueio_depois_min
        };
        let noticia = dono != Dono::Manual && aj.noticia_bloqueio_ligado && self.noticias.iter().any(perto);
        let respiro = (aj.estagionamento_min_s * S as f64) as Ns;
        [
            ("conta", self.trava.is_none() && self.depois.is_none(), if self.depois.is_some() { "o motor vai encerrar ou trocar de conta" }
             else { "a conta esta' travada (destravar_tudo)" }),
            ("ativo", !self.ativo_travado[i], "o ativo esta' travado (destravar)"),
            ("sinal", self.ligado[d] && !self.reprovado.get(d).is_some_and(|r| *r), "o sinal esta' desligado (set_sinal_win)"),
            ("leilao", !self.leilao[i] && !self.espera_fresco[i], "leilao: espera negocio ou livro fresco"),
            ("posicao", !m.em_duvida(), "a corretora mostra outra posicao: nada abre ate' as contas baterem"),
            ("janela do ativo", (aj.entrada_ini_hhmm[i]..aj.entrada_fim_hhmm[i]).contains(&hhmm),
             "fora da janela de entrada do ativo"),
            ("janela do sinal", (self.janela[d].0..self.janela[d].1).contains(&s), "fora do horario do sinal"),
            ("zeragem", self.zeragem[i].map_or(true, |z| s < z), "a zeragem do ativo ja' passou (set_zeragem)"),
            ("noticia", !noticia, "perto de uma noticia importante"),
            ("dia do sinal", ignora || dentro(do_dono, self.limite_dono[d], sem_perda), "o limite do dia do sinal"),
            ("dia do ativo", ignora || dentro(self.do_ativo(a), self.limite_ativo[i], sem_perda), "o limite do dia do ativo"),
            ("contratos", ate(teto, m.exposicao()), "passa do teto de contratos do ativo"),
            ("contratos da conta", ignora || da_conta, "passa do limite de contratos da conta"),
            ("margem", aj.capital_alocado <= 0.0 || cabe, "sem margem para a ordem"),
            ("ordens por minuto",
             (self.ordens_no_minuto.len() as i64) < aj.max_ordens_minuto
                 && (dono == Dono::Manual || m.posicao != 0 || agora - self.ultima_ordem[i] >= respiro),
             "espera o ritmo das ordens"),
        ]
    }

    /// Com `colar_entrada_reais`: o preco limite da entrada (0 = a mercado, tambem quando o livro nao presta).
    fn colado(&self, agora: Ns, a: Ativo, lado: Lado) -> f64 {
        let m = &self.mesas[a as usize];
        if self.aj.colar_entrada_reais <= 0.0 || !m.livro_bom(agora) {
            return 0.0;
        }
        let de = if lado == Lado::Compra { m.ask } else { m.bid };
        let ate = (de + lado.f() * self.aj.colar_entrada_reais / a.reais_por_ponto()) / a.tick();
        (if lado == Lado::Compra { ate.floor() } else { ate.ceil() }) * a.tick()
    }

    /// Pode abrir ou aumentar? So' a entrada passa aqui: fechar e reduzir nunca sao barrados.
    pub fn pode_abrir(&mut self, agora: Ns, dono: Dono, a: Ativo, qtd: i64) -> Result<(), &'static str> {
        self.limites(agora, dono, a, qtd).iter().find(|x| !x.1).map_or(Ok(()), |x| Err(x.2))
    }

    /// O operador quer aumentar, direto na corretora, uma ordem que ja' esta' la': `de` e `para` = o que falta executar dela, agora e
    /// depois. So' a parte que abre passa pelos limites, os de uma ordem nova. `r` = a ordem, se e' do motor: o aumento ja' conta.
    pub fn aumentar(&mut self, agora: Ns, r: Option<Ref>, a: Ativo, lado: Lado, de: i64, para: i64) -> Result<(), &'static str> {
        let p = self.mesas[a as usize].posicao;
        let fecha = if p != 0 && Lado::de(p) != lado { p.abs() } else { 0 };
        let abre = (para - fecha).max(0) - (de - fecha).max(0);
        if abre > 0 {
            self.pode_abrir(agora, Dono::Manual, a, abre)?;
            self.contar_ordem(agora, a);
        }
        if let Some(r) = r {
            self.mesas[a as usize].cresceu(r, para - de);
        }
        Ok(())
    }

    /// Fora do leilao, dentro do horario e com negocio fresco: o que libera a entrada.
    pub fn negociavel(&self, agora: Ns, a: Ativo) -> bool {
        let (i, s) = (a as usize, self.segundo(agora, a));
        !self.leilao[i] && !self.espera_fresco[i] && agora - self.hora[i] * MS < FRESCO
            && (self.aj.entrada_ini_hhmm[i]..self.aj.entrada_fim_hhmm[i]).contains(&(s / 3600 * 100 + s / 60 % 60))
    }

    fn do_ativo(&self, a: Ativo) -> f64 {
        let m = &self.mesas[a as usize];
        let aberto = if self.aj.limite_ativo_inclui_flutuante { m.flutuante() } else { 0.0 };
        m.realizado + aberto - self.aj.custo[a as usize] * m.contratos as f64
    }

    fn zerar_na_hora(&mut self, agora: Ns, a: Ativo, out: &mut Vec<Comando>, fatos: &mut Vec<Fato>) {
        let m = &self.mesas[a as usize];
        if m.livre() || m.saindo() || !self.zeragem[a as usize].is_some_and(|z| self.segundo(agora, a) >= z) {
            return;
        }
        self.rajada[a as usize] = None;
        self.na_mesa(agora, a, out, fatos, |m, cx| m.sair(cx, Motivo::Zeragem));
    }

    /// O limite do dia do ativo so' fecha a posicao do operador, e so' se ele pediu para obedecer (`manual_ignora_risco` 0).
    fn vigiar_o_ativo(&mut self, agora: Ns, a: Ativo, out: &mut Vec<Comando>, fatos: &mut Vec<Fato>) {
        let i = a as usize;
        if self.aj.manual_ignora_risco || self.mesas[i].dono != Some(Dono::Manual) || self.mesas[i].saindo() {
            return;
        }
        let (x, l) = (self.do_ativo(a), self.limite_ativo[i]);
        let perdeu = x <= -l.perda && agora >= self.sem_perda && agora >= self.sem_perda_ativo[i];
        if perdeu || x >= l.meta {
            let motivo = if perdeu { Motivo::PerdaDoDia } else { Motivo::MetaDoDia };
            self.na_mesa(agora, a, out, fatos, |m, cx| m.sair(cx, motivo));
        }
    }

    /// A meta e a perda do dia: fecham tudo e travam a conta, uma vez por nivel.
    fn vigiar_a_conta(&mut self, agora: Ns, out: &mut Vec<Comando>, fatos: &mut Vec<Fato>) {
        let x = self.resultado();
        self.pico = self.pico.max(x);
        self.vigiar_a_gestao(agora, x, out, fatos);
        let perda = self.nivel_perda().filter(|_| agora >= self.sem_perda);
        let achou = match (self.aj.nivel_meta(), perda) {
            _ if self.aj.nivel_liquidacao().is_some_and(|l| x <= l) => self.aj.nivel_liquidacao().map(|l| (Motivo::Liquidacao, l)),
            (_, Some(p)) if x <= p => Some((Motivo::PerdaDoDia, p)),
            (Some(m), _) if x >= m => Some((Motivo::MetaDoDia, m)),
            _ => None,
        };
        if let Some((motivo, nivel)) = achou {
            if self.nivel_disparado != Some(nivel) {
                self.nivel_disparado = Some(nivel);
                self.trava = Some(motivo);
                self.fila_sinais.clear();
                self.fechar_tudo(agora, motivo, out, fatos);
            }
        } else if perda.is_some_and(|p| !self.avisou_perda && x <= p * self.aj.pct_alerta) {
            self.avisou_perda = true;
            fatos.push(Fato::Aviso { ativo: Ativo::Win, texto: "o dia chegou perto da perda maxima" });
        }
    }

    /// Perdas seguidas, a queda desde o pico e o teto de perda em R$: travam a conta e fecham o que e' de sinal.
    fn vigiar_a_gestao(&mut self, agora: Ns, x: f64, out: &mut Vec<Comando>, fatos: &mut Vec<Fato>) {
        let aj = &self.aj;
        let passou = (aj.perda_maxima_dia_global > 0.0 && x <= -aj.perda_maxima_dia_global)
            || (aj.drawdown_maximo > 0.0 && self.pico - x >= aj.drawdown_maximo)
            || (aj.perdas_consecutivas_max > 0 && self.seguidas >= aj.perdas_consecutivas_max);
        if !passou || self.trava.is_some() || agora < self.sem_perda {
            return;
        }
        let livre = aj.manual_ignora_risco;
        self.trava = Some(Motivo::Gestao);
        self.fila_sinais.clear();
        for a in Ativo::TODOS {
            if !livre || self.mesas[a as usize].dono.is_some_and(Dono::sinal) {
                (self.fila[a as usize], self.rajada[a as usize]) = (None, None);
                self.na_mesa(agora, a, out, fatos, |m, cx| m.sair(cx, Motivo::Gestao));
            }
        }
    }

    /// Um ajuste mudou: o que ele muda na posicao aberta vale agora, sem esperar o proximo negocio.
    pub fn reconferir(&mut self, agora: Ns, out: &mut Vec<Comando>, fatos: &mut Vec<Fato>) {
        for a in Ativo::TODOS {
            self.na_mesa(agora, a, out, fatos, |m, cx| m.reconciliar(cx));
            self.zerar_na_hora(agora, a, out, fatos);
        }
        self.vigiar_a_conta(agora, out, fatos);
    }

    /// O servidor de ordens caiu; e voltou, ou uma corretora por ele: o que ele recusou por estar fora vai de novo.
    pub fn servidor_caiu(&mut self) {
        self.mesas.iter_mut().for_each(Mesa::servidor_caiu);
    }
    pub fn servidor_voltou(&mut self, agora: Ns, out: &mut Vec<Comando>, fatos: &mut Vec<Fato>) {
        for a in Ativo::TODOS {
            self.na_mesa(agora, a, out, fatos, |m, cx| m.servidor_voltou(cx));
        }
    }

    /// Fecha tudo e esquece o que ainda ia abrir.
    pub fn fechar_tudo(&mut self, agora: Ns, motivo: Motivo, out: &mut Vec<Comando>, fatos: &mut Vec<Fato>) {
        (self.fila, self.rajada) = ([None; 3], [None; 3]);
        for a in Ativo::TODOS {
            self.na_mesa(agora, a, out, fatos, |m, cx| m.sair(cx, motivo));
        }
    }

    /// Solta as travas. Com o resultado ainda alem do nivel, a trava volta quando o nivel mudar ou no proximo dia.
    pub fn destravar(&mut self) {
        (self.trava, self.seguidas) = (None, 0);
        self.ativo_travado = [false; 3];
    }

    // ------------------------------------------------------------------------------------------------ o operador
    pub fn pedir(&mut self, agora: Ns, a: Ativo, mut o: OrdemManual, out: &mut Vec<Comando>, fatos: &mut Vec<Fato>) {
        let m = &self.mesas[a as usize];
        if m.saindo() && m.dono == Some(Dono::Manual) && agora >= o.desde && m.posicao * o.lado.sinal() < 0 {
            // a posicao ja' esta' fechando: a ordem contraria conta com o que ela fecha, e a saida tenta ja'
            o.qtd -= m.posicao.abs();
            self.na_mesa(agora, a, out, fatos, |m, cx| m.sair(cx, Motivo::Operador));
        }
        self.fila[a as usize] = Some(o).filter(|o| o.qtd > 0);
        self.atender_o_operador(agora, out, fatos);
    }

    fn atender_o_operador(&mut self, agora: Ns, out: &mut Vec<Comando>, fatos: &mut Vec<Fato>) {
        for a in Ativo::TODOS {
            let Some(mut o) = self.fila[a as usize].take() else { continue };
            if agora > o.ate {
                fatos.push(Fato::Aviso { ativo: a, texto: "a ordem do operador venceu sem sair" });
            } else if agora < o.desde {
                self.fila[a as usize] = Some(o);
            } else if let Err(porque) = self.atender(agora, a, &mut o, out, fatos) {
                if o.espera != porque {
                    o.espera = porque;
                    if !porque.is_empty() {
                        fatos.push(Fato::Aviso { ativo: a, texto: porque });
                    }
                }
                self.fila[a as usize] = Some(o);
            }
        }
    }

    /// Mesmo lado aumenta; contrario menor reduz, igual fecha, maior vira. `Err` = espera, e por que.
    fn atender(&mut self, agora: Ns, a: Ativo, o: &mut OrdemManual, out: &mut Vec<Comando>, fatos: &mut Vec<Fato>)
               -> Result<(), &'static str> {
        let m = &self.mesas[a as usize];
        if m.saindo() {
            return Err(""); // e' a virada: o resto entra assim que a posicao fechar
        }
        if !m.livre() && m.dono != Some(Dono::Manual) {
            return Err("o ativo esta' com o sinal: a ordem espera a vez");
        }
        let tem = m.posicao.abs();
        if tem != 0 && Lado::de(m.posicao) != o.lado {
            if o.preco > 0.0 {
                if o.qtd != tem || o.expira != Ns::MAX {
                    return Err(SO_FECHA);
                }
                // fechar a limite = o ganho naquele preco; o stop continua protegendo ate' la'
                let p = Protecoes { gain_preco: Some(o.preco), ..Default::default() };
                self.na_mesa(agora, a, out, fatos, |m, cx| m.proteger(cx, p, agora / MS));
                return Ok(());
            }
            if o.qtd < tem {
                self.na_mesa(agora, a, out, fatos, |m, cx| m.reduzir(cx, o.qtd));
                return Ok(());
            }
            self.na_mesa(agora, a, out, fatos, |m, cx| m.sair(cx, Motivo::Operador));
            o.qtd -= tem;
            return if o.qtd > 0 { Err("") } else { Ok(()) };
        }
        self.pode_abrir(agora, Dono::Manual, a, o.qtd)?;
        // o que a ordem pede; depois o que a operacao ja' tem; o do `manual_sinal` so' completa
        let p = o.protecoes.por_cima(self.mesas[a as usize].manual.p).por_cima(self.protecoes[Dono::Manual as usize]);
        if o.preco == 0.0 {
            o.preco = self.colado(agora, a, o.lado);
            o.expira = if o.preco > 0.0 { agora + COLADA } else { o.expira };
        }
        self.na_mesa(agora, a, out, fatos, |m, cx| {
            let r = m.entrar(cx, Dono::Manual, o.lado, o.qtd, o.preco);
            m.expira(r, o.expira);
            if !p.vazia() {
                m.manual.definir(p, agora / MS);
            }
        });
        self.contar_ordem(agora, a);
        Ok(())
    }

    /// A rajada: uma ordem neste negocio, se couber. O que a trava segura fica para o negocio seguinte; com o negocio `velho` nada
    /// abre, e os que passaram nao se compensam. A que fecha (a alternada) nunca espera.
    fn passo_da_rajada(&mut self, agora: Ns, a: Ativo, velho: bool, out: &mut Vec<Comando>, fatos: &mut Vec<Fato>) {
        let i = a as usize;
        let Some(mut j) = self.rajada[i] else { return };
        let m = &self.mesas[i];
        let cheia = j.pos_max > 0 && !j.alternar && m.exposicao() + j.qtd > j.pos_max;
        if j.feitas >= j.n || agora > j.ate || cheia {
            self.rajada[i] = None;
            fatos.push(Fato::Aviso { ativo: a, texto: if j.feitas >= j.n { "rajada concluida" } else { "rajada parou antes do fim" } });
            return;
        }
        if m.saindo() || !m.livre() && m.dono != Some(Dono::Manual) || j.alternar && m.urgente() {
            return;
        }
        if j.alternar && m.posicao != 0 {
            self.na_mesa(agora, a, out, fatos, |m, cx| m.sair(cx, Motivo::Operador));
        } else {
            if velho != j.esperando {
                j.esperando = velho;
                self.rajada[i] = Some(j);
                if velho {
                    fatos.push(Fato::Aviso { ativo: a, texto: "os negocios estao chegando atrasados: a rajada espera o preco atual" });
                }
            }
            if velho || self.pode_abrir(agora, Dono::Manual, a, j.qtd).is_err() {
                return;
            }
            self.na_mesa(agora, a, out, fatos, |m, cx| m.entrar(cx, Dono::Manual, j.lado, j.qtd, 0.0));
            self.contar_ordem(agora, a);
        }
        j.feitas += 1;
        self.rajada[i] = Some(j);
    }

    // ------------------------------------------------------------------------------------------------ o caminho
    /// Manda, em cada ativo, a ordem que a corretora vai recusar. So' antes das 08:54:30 (ou depois das 20:05).
    pub fn abrir_caminhos(&mut self, agora: Ns, out: &mut Vec<Comando>) -> Result<(), &'static str> {
        let s = segundo_do_dia(agora / MS);
        if (8 * 3600 + 54 * 60 + 30..20 * 3600 + 5 * 60).contains(&s) {
            return Err("so' antes das 08:54:30 ou depois das 20:05");
        }
        for ativo in Ativo::TODOS {
            let r = self.prox;
            self.prox += 1;
            out.push(Comando::Limite { r, ativo, lado: Lado::Compra, qtd: 1, preco: 0.01 });
            self.caminhos.push(Caminho { r, ativo, cancela: agora + 3 * S });
        }
        Ok(())
    }

    fn caminho(&mut self, r: Ref, s: &Situacao, fatos: &mut Vec<Fato>) -> bool {
        let Some(i) = self.caminhos.iter().position(|c| c.r == r) else { return false };
        if s.estado.final_() {
            let c = self.caminhos.swap_remove(i);
            fatos.push(Fato::Aviso {
                ativo: c.ativo,
                texto: if s.executada > 0 { "*** a ordem do caminho EXECUTOU ***" } else { "caminho aberto" },
            });
        }
        true
    }

    /// Viva depois de 3 s: cancela, e insiste ate' ela acabar.
    fn cuidar_dos_caminhos(&mut self, agora: Ns, out: &mut Vec<Comando>) {
        for c in self.caminhos.iter_mut().filter(|c| agora >= c.cancela) {
            c.cancela = agora + 10 * S; // o pedido pode ser recusado: repete ate' a ordem acabar
            out.push(Comando::Cancelar { r: c.r });
        }
    }
}

impl OrdemManual {
    pub fn nova(lado: Lado, qtd: i64, preco: f64, agora: Ns) -> OrdemManual {
        OrdemManual { lado, qtd, preco, protecoes: Protecoes::default(), desde: 0, ate: agora + 15 * 60 * S, expira: Ns::MAX,
                      espera: "" }
    }
}

/// O que so' interessa aos sinais: sem nenhum no motor, nao se diz.
fn avisar_dos_sinais(fatos: &mut Vec<Fato>, texto: &'static str) {
    if N_SINAIS > 0 {
        fatos.push(Fato::Aviso { ativo: Ativo::Win, texto });
    }
}

#[cfg(test)]
mod testes {
    use super::*;
    use crate::slots::Regua;

    const A: Dono = Dono::TODOS[0];
    const B: Dono = Dono::TODOS[N_SINAIS.saturating_sub(1)];

    const DIA0: Ms = 1_797_217_200_000; // 14/12/2026 00:00
    fn em(h: i64, m: i64) -> Ms {
        DIA0 + (h * 60 + m) * 60_000
    }
    fn neg(ms: Ms, preco: f64) -> Evento {
        Evento::Negocio(Ativo::Win, Negocio { ms, preco, qtd: 1, tipo: 2, ..Default::default() })
    }
    struct T {
        n: Nucleo,
        out: Vec<Comando>,
        fatos: Vec<Fato>,
        dono: Dono,
    }
    impl T {
        fn novo(abre: (i64, i64)) -> T {
            let mut n = Nucleo::novo(Ajustes::default());
            n.preparar(dia_de(DIA0), Preparo { u: 3000.0, fechamentos: vec![166_000.0; 1020], troca: false });
            let mut t = T { n, out: vec![], fatos: vec![], dono: A };
            t.ev(em(abre.0, abre.1), neg(em(abre.0, abre.1), 166_500.0));
            t
        }
        fn ev(&mut self, ms: Ms, e: Evento) {
            self.n.evento(ms * MS, &e, &mut self.out, &mut self.fatos);
        }
        /// Um sinal que nasceu em `nasceu`, com um negocio em `ms`.
        fn sinal(&mut self, nasceu: Ms, ms: Ms, preco: f64) -> usize {
            // o relogio so' aceita um salto grande depois de 5 negocios
            for _ in 0..6 {
                self.ev(ms, neg(ms, preco));
            }
            self.n.fila_sinais.push_back(Sinal { dono: self.dono, ms: nasceu, lado: Lado::Compra, prazo: 0, decisao: nasceu });
            self.anda(ms, preco)
        }
        fn anda(&mut self, ms: Ms, preco: f64) -> usize {
            let antes = self.out.len();
            self.ev(ms, neg(ms, preco));
            self.out[antes..].iter().filter(|c| matches!(c, Comando::Mercado { .. })).count()
        }
        /// Um negocio que chega em `chega` com a hora `ms`.
        fn anda_fora(&mut self, chega: Ms, ms: Ms, preco: f64) -> usize {
            let antes = self.out.len();
            self.ev(chega, neg(ms, preco));
            self.out[antes..].iter().filter(|c| matches!(c, Comando::Mercado { .. })).count()
        }
        /// Os sinais que esperam a vez e os que foram barrados.
        fn na_fila(&self) -> (usize, usize) {
            (self.n.fila_sinais.len(), self.fatos.iter().filter(|f| matches!(f, Fato::Barrado { .. })).count())
        }
        /// A ultima ordem a mercado executa inteira.
        fn executa(&mut self, ms: Ms, preco: f64) {
            let c = self.out.iter().rev().find_map(|c| if let Comando::Mercado { r, qtd, .. } = c { Some((*r, *qtd)) } else { None });
            let (r, qtd) = c.unwrap();
            self.ev(ms, Evento::Ordem(r, Situacao { executada: qtd, medio: preco, estado: EstadoOrdem::Executada }));
        }
        fn executa_e_conta(&mut self, ms: Ms) -> i64 {
            self.executa(ms, 166_500.0);
            self.n.mesas[0].posicao
        }
        /// Derruba as pernas vivas (a corretora as cancela).
        fn sem_pernas(&mut self, ms: Ms) {
            let v: Vec<Ref> = self.n.mesas[0].ordens().iter().filter(|o| o.viva() && o.papel != Papel::Saida).map(|o| o.r).collect();
            for r in v {
                self.ev(ms, Evento::Ordem(r, Situacao { executada: 0, medio: 0.0, estado: EstadoOrdem::Cancelada }));
            }
        }
        /// Fecha a posicao em `preco`.
        fn fecha(&mut self, ms: Ms, preco: f64) {
            self.n.na_mesa(ms * MS, Ativo::Win, &mut self.out, &mut self.fatos, |m, cx| m.sair(cx, Motivo::Operador));
            self.sem_pernas(ms);
            self.ev(ms, Evento::Tempo);
            self.executa(ms, preco);
            assert_eq!(self.n.mesas[0].posicao, 0);
        }
    }

    #[test]
    fn a_troca_de_conta_leva_o_calculo_e_o_preparo() {
        let mut t = T::novo((9, 0));
        let mut n = Nucleo::novo(Ajustes::default());
        n.mercado_de(&mut t.n);
        assert!(n.calculo.is_some() && n.preparo.pronto() && n.dia_vale, "sem o calculo os sinais morrem ate' amanha");
        std::mem::swap(&mut t.n, &mut n);
        t.sinal(em(9, 30), em(9, 30), 166_500.0);
        assert_eq!(t.executa_e_conta(em(9, 30)), 1, "o sinal abre na conta nova");
    }

    #[test]
    fn o_pedido_do_calculo_vira_ordem() {
        let mut t = T::novo((10, 0));
        t.n.dia_vale = true;
        let marcado = |ms, qtd| Evento::Negocio(Ativo::Win, Negocio { ms, preco: 166_500.0, qtd, tipo: 2, ..Default::default() });
        assert!(t.out.is_empty());
        t.ev(em(10, 0) + 100, marcado(em(10, 0) + 100, crate::slots::prova2a05::MARCA));
        assert_eq!(t.out.iter().filter(|c| matches!(c, Comando::Mercado { .. })).count(), 1);
        assert_eq!(t.anda(em(10, 0) + 200, 166_500.0), 0, "uma vez so'");
        assert_eq!((t.executa_e_conta(em(10, 0) + 220), t.n.mesas[0].dono), (1, Some(B)));
    }

    #[test]
    fn o_sinal_abre_uma_vez_com_a_quantidade_dele() {
        let mut t = T::novo((9, 3));
        t.n.qtd[0] = 2;
        assert_eq!(t.sinal(em(10, 0), em(10, 0) + 5, 166_500.0), 1);
        assert_eq!(t.anda(em(10, 0) + 6, 166_500.0), 0);
        t.executa(em(10, 0) + 20, 166_505.0);
        assert_eq!((t.n.mesas[0].posicao, t.n.mesas[0].dono), (2, Some(A)));
        assert_eq!(t.n.do_sinal.len(), 1);
        let nv = t.n.mesas[0].niveis(&t.n.aj);
        let saida = &A.ficha().unwrap().saida;
        assert_eq!(nv.stop, Some(166_505.0 - 3000.0 * saida.stop), "o stop da ficha dele");
    }

    #[test]
    fn o_sinal_que_nao_entra_diz_por_que() {
        let barrados = |t: &T| t.fatos.iter().filter_map(|f| if let Fato::Barrado { dono, ms, motivo, .. } = f { Some((*dono, *ms, *motivo)) } else { None })
            .collect::<Vec<_>>();
        // barrado por um limite ate' vencer: vale o ultimo motivo, dito uma vez so'
        let mut t = T::novo((9, 3));
        t.n.ativo_travado[0] = true;
        assert_eq!(t.sinal(em(10, 0), em(10, 0) + 5, 166_500.0), 0);
        assert!(barrados(&t).is_empty(), "enquanto vale, ainda pode entrar");
        for k in 0..8 {
            t.anda(em(10, 1) + 1 + k, 166_500.0);
        }
        assert_eq!(barrados(&t), [(A, em(10, 0), "o ativo esta' travado (destravar)")]);
        // o WIN ocupado por outra operacao
        let mut t = T::novo((9, 3));
        t.n.mesas[0].posicao = 1;
        t.n.mesas[0].dono = Some(Dono::Manual);
        t.sinal(em(10, 0), em(10, 0) + 5, 166_500.0);
        for k in 0..8 {
            t.anda(em(10, 1) + 1 + k, 166_500.0);
        }
        assert_eq!(barrados(&t), [(A, em(10, 0), "o WIN estava ocupado por outra operacao")]);
        // desligado: sai na hora
        let mut t = T::novo((9, 3));
        t.n.ligado[0] = false;
        t.sinal(em(10, 0), em(10, 0) + 5, 166_500.0);
        assert_eq!(barrados(&t), [(A, em(10, 0), "o sinal esta' desligado")]);
        // o que entra nao diz nada
        let mut t = T::novo((9, 3));
        assert_eq!(t.sinal(em(10, 0), em(10, 0) + 5, 166_500.0), 1);
        assert!(barrados(&t).is_empty());
    }

    #[test]
    fn o_sinal_velho_ou_de_antes_da_ultima_entrada_nao_vale() {
        let mut t = T::novo((9, 3));
        assert_eq!(t.sinal(em(10, 0), em(10, 1) + 1, 166_500.0), 0, "passou de 60 s");
        assert_eq!(t.sinal(em(10, 5), em(10, 6), 166_500.0), 1, "60 s ainda vale");
        t.executa(em(10, 6), 166_500.0);
        t.fecha(em(10, 6) + 100, 166_400.0);
        assert_eq!(t.sinal(em(10, 5) + 30_000, em(10, 6) + 200, 166_400.0), 0, "tem 30 s, mas nasceu antes da entrada");
        assert_eq!(t.sinal(em(10, 6) + 150, em(10, 6) + 3000, 166_400.0), 1);
    }

    /// Um sinal que nasce no negocio de `ms`, que so' chega em `chega`: quantas ordens a mercado saem.
    fn nasce(t: &mut T, ms: Ms, chega: Ms) -> usize {
        let antes = t.out.len();
        t.n.novos.push(Sinal { dono: A, ms, lado: Lado::Compra, prazo: 0, decisao: ms });
        t.ev(chega, neg(ms, 166_500.0));
        t.out[antes..].iter().filter(|c| matches!(c, Comando::Mercado { .. })).count()
    }

    #[test]
    fn a_fita_atrasada_nao_decide_entrada_nem_dobra() {
        for (atraso, entra) in [(0, 1), (4_999, 1), (5_000, 0), (90_000, 0)] {
            let mut t = T::novo((9, 3));
            assert_eq!(nasce(&mut t, em(9, 3) + 30_000, em(9, 3) + 30_000 + atraso), entra, "{atraso} ms de atraso");
            let disse = t.fatos.iter().filter(|f| matches!(f, Fato::Barrado { motivo, .. } if motivo.contains("atrasada"))).count();
            assert_eq!(disse, 1 - entra);
        }
        let mut t = T::novo((9, 3));
        t.sinal(em(10, 0), em(10, 0), 166_500.0);
        t.executa(em(10, 0), 166_500.0);
        let contra = 166_500.0 - 0.5 * 3000.0 * A.ficha().unwrap().saida.stop;
        let antes = t.out.len();
        t.ev(em(10, 0) + 15_000, neg(em(10, 0) + 5_000, contra));
        assert!(!t.out[antes..].iter().any(|c| matches!(c, Comando::Mercado { .. })), "dobrou num preco de 10 s atras");
        assert_eq!(t.anda(em(10, 0) + 16_000, contra), 1, "com a fita em dia ela dobra");
    }

    /// Um pregao em que a fita para em `parou` e volta em `volta`; o 1o negocio da volta e' do `tipo`.
    fn com_buraco(parou: Ms, volta: Ms, tipo: i32) -> T {
        let mut t = T::novo((9, 3));
        for ms in (em(9, 4)..=parou).step_by(60_000) {
            t.anda(ms, 166_500.0);
        }
        for k in 0..6 {
            let n = Negocio { ms: volta + k, preco: 166_800.0, qtd: 1, tipo: if k == 0 { tipo } else { 2 }, ..Default::default() };
            t.ev(volta + k, Evento::Negocio(Ativo::Win, n));
        }
        t
    }

    #[test]
    fn a_fita_que_faltou_tira_o_dia_dos_sinais_e_a_inteira_nao() {
        let entra = |parou, volta: Ms, tipo| nasce(&mut com_buraco(parou, volta, tipo), volta + 10, volta + 10);
        assert_eq!(entra(em(10, 0), em(10, 2), 2), 0, "faltaram 2 min");
        assert_eq!(entra(em(10, 0), em(10, 2) - 1, 2), 1, "menos que isso ainda vale");
        assert_eq!(entra(em(10, 0), em(10, 30), TT_LEILAO), 1, "um leilao para a fita e nao falta nada");
        assert_eq!(entra(em(17, 30), em(17, 40), 2), 1, "depois das 17:30 os sinais nao contam nada");
        // o que nasce no proprio salto tambem nao vale
        let mut t = T::novo((9, 3));
        for k in 0..5 {
            t.anda(em(10, 0) + k, 166_800.0);
        }
        assert_eq!(nasce(&mut t, em(10, 0) + 5, em(10, 0) + 5), 0);
    }

    #[test]
    fn o_operador_sabe_uma_vez_que_faltou_fita_e_o_dia_nao_entra_na_historia() {
        let mut t = com_buraco(em(10, 0), em(10, 2), 2);
        assert!(t.n.dia_vale && t.n.resumo().is_some());
        let mut f = vec![];
        t.n.conferir_a_fita(&mut f);
        t.n.conferir_a_fita(&mut f);
        assert_eq!(f.len(), 1);
        assert!(!t.n.dia_vale && t.n.resumo().is_none(), "um pedaco do dia nao faz a unidade dos proximos");
        assert!(t.n.calculo.is_some(), "o prazo da posicao aberta conta pelo relogio dos sinais");
        let mut t = com_buraco(em(10, 0), em(10, 1), 2);
        t.n.conferir_a_fita(&mut f);
        assert!(f.len() == 1 && t.n.dia_vale, "a fita inteira nao diz nada");
    }

    #[test]
    fn um_negocio_com_a_hora_adiantada_nao_zera_nem_tranca_nem_vira_o_dia() {
        // as 10:00 chega um negocio marcado 18:30, depois da zeragem do ativo; e outro com a data de amanha
        let errados = |t: &mut T| {
            t.ev(em(10, 0) + 1000, neg(em(18, 30), 166_500.0));
            t.ev(em(10, 0) + 2000, neg(em(24 + 10, 0), 166_500.0));
        };
        let mut t = T::novo((9, 3));
        t.n.pedir(em(10, 0) * MS, Ativo::Win, OrdemManual::nova(Lado::Compra, 1, 0.0, em(10, 0) * MS), &mut t.out, &mut t.fatos);
        t.executa(em(10, 0), 166_500.0);
        errados(&mut t);
        assert_eq!((t.n.mesas[0].posicao, t.n.mesas[0].saindo()), (1, false), "zerou as 10:00");
        assert_eq!(t.n.pode_abrir((em(10, 0) + 3000) * MS, Dono::Manual, Ativo::Win, 1), Ok(()));
        assert_eq!(t.n.dia, dia_de(DIA0), "virou o dia: as contas zeram e a trava solta");
        // e a do sinal, tambem na subida no meio do pregao, em que o relogio dele nao existe
        for reinicio in [false, true] {
            let mut t = T::novo((9, 3));
            t.sinal(em(10, 0), em(10, 0), 166_500.0);
            t.executa(em(10, 0), 166_500.0);
            if reinicio {
                t.n.dia_perdido(dia_de(DIA0), &mut t.fatos);
            }
            errados(&mut t);
            assert_eq!((t.n.mesas[0].posicao, t.n.mesas[0].saindo()), (1, false), "reinicio: {reinicio}");
        }
    }

    #[test]
    fn o_sinal_que_esperava_a_vez_nao_entra_depois_da_hora_de_zerar() {
        // o WIN esta' com o operador as 17:29:50, e so' fica livre as 17:30:20
        let mut t = T::novo((9, 3));
        t.n.pedir(em(17, 29) * MS, Ativo::Win, OrdemManual::nova(Lado::Venda, 1, 0.0, em(17, 29) * MS), &mut t.out, &mut t.fatos);
        t.executa(em(17, 29), 166_500.0);
        assert_eq!(t.sinal(em(17, 29) + 50_000, em(17, 29) + 50_000, 166_500.0), 0);
        for k in 0..6 {
            t.anda(em(17, 30) + 20_000 + k, 166_500.0);
        }
        t.fecha(em(17, 30) + 20_010, 166_500.0);
        assert_eq!((t.anda(em(17, 30) + 20_011, 166_500.0), t.n.mesas[0].exposicao(), t.n.ops[0]), (0, 0, 0), "entraria para sair no negocio seguinte");
        assert!(t.fatos.iter().any(|f| matches!(f, Fato::Barrado { motivo: "a hora de zerar os sinais ja' passou", .. })));
        // o que nasce antes da hora entra como sempre
        let mut t = T::novo((9, 3));
        assert_eq!(t.sinal(em(17, 29) + 59_990, em(17, 29) + 59_990, 166_500.0), 1);
    }

    #[test]
    fn para_no_primeiro_dia_positivo_e_na_terceira() {
        for (saida, segue) in [(166_510.0, 0), (166_490.0, 1)] {
            let mut t = T::novo((9, 3));
            t.sinal(em(10, 0), em(10, 0), 166_500.0);
            t.executa(em(10, 0), 166_500.0);
            t.fecha(em(10, 1), saida);
            assert_eq!(t.sinal(em(10, 5), em(10, 5), 166_500.0), segue, "saiu a {saida}");
        }
        let mut t = T::novo((9, 3));
        for k in 0..4 {
            let abriu = t.sinal(em(10, 5 * k), em(10, 5 * k), 166_500.0);
            assert_eq!(abriu, usize::from(k < 3), "a {k}");
            if abriu == 1 {
                t.executa(em(10, 5 * k), 166_500.0);
                t.fecha(em(10, 5 * k + 1), 166_490.0);
            }
        }
    }

    #[test]
    fn so_com_o_dia_inteiro_o_preparo_e_o_sinal_ligado() {
        let mut t = T::novo((9, 6));
        assert!(!t.n.dia_vale);
        t.n.dia_vale = true;
        t.n.ligado[0] = false;
        assert_eq!(t.sinal(em(10, 0), em(10, 0), 166_500.0), 0);
        t.n.ligado[0] = true;
        assert_eq!(t.anda(em(10, 0) + 1, 166_500.0), 0, "o sinal de quando estava desligado se perde");
        assert_eq!(t.sinal(em(10, 1), em(10, 1), 166_500.0), 1);
    }

    #[test]
    fn com_o_operador_posicionado_o_sinal_espera_a_vez() {
        let mut t = T::novo((9, 3));
        t.n.pedir(em(9, 59) * MS, Ativo::Win, OrdemManual::nova(Lado::Venda, 1, 0.0, em(9, 59) * MS), &mut t.out, &mut t.fatos);
        t.executa(em(9, 59), 166_500.0);
        assert_eq!(t.sinal(em(10, 0), em(10, 0), 166_500.0), 0);
        t.anda(em(10, 0) + 29_990, 166_500.0); // fita fresca ao liberar o WIN
        t.n.na_mesa((em(10, 0) + 30_000) * MS, Ativo::Win, &mut t.out, &mut t.fatos, |m, cx| m.sair(cx, Motivo::Operador));
        t.executa(em(10, 0) + 30_010, 166_500.0);
        assert_eq!(t.n.mesas[0].exposicao(), 1, "entrou no mesmo aviso que fechou a do operador");
        // e a ordem do operador espera o sinal
        t.executa(em(10, 0) + 30_020, 166_500.0);
        t.n.pedir(em(10, 1) * MS, Ativo::Win, OrdemManual::nova(Lado::Venda, 1, 0.0, em(10, 1) * MS), &mut t.out, &mut t.fatos);
        assert_eq!((t.n.mesas[0].posicao, t.n.fila[0].is_some()), (1, true));
    }

    #[test]
    fn a_dobra_uma_vez_e_so_se_couber() {
        for (teto, dobrou) in [(5, 1), (1, 0)] {
            let mut t = T::novo((9, 3));
            t.n.aj.teto_contratos[0] = teto;
            t.sinal(em(10, 0), em(10, 0), 166_500.0);
            t.executa(em(10, 0), 166_500.0);
            let contra = 0.5 * 3000.0 * A.ficha().unwrap().saida.stop;
            assert_eq!(t.anda(em(10, 0) + 5000, 166_500.0 - contra), dobrou, "teto {teto}");
            assert_eq!(t.anda(em(10, 0) + 5001, 166_495.0 - contra), 0);
        }
    }

    #[test]
    fn o_dia_seguinte_zera_as_contas_e_solta_a_trava() {
        let mut t = T::novo((9, 3));
        t.sinal(em(10, 0), em(10, 0), 166_500.0);
        t.executa(em(10, 0), 166_500.0);
        t.fecha(em(10, 1), 166_510.0);
        t.n.trava = Some(Motivo::MetaDoDia);
        assert!((t.n.resultado() - 1.5).abs() < 1e-9 && (t.n.ganho[0] - 1.5).abs() < 1e-9);
        t.ev(em(33, 2), neg(em(33, 2), 167_000.0));
        assert_eq!((t.n.resultado(), t.n.ganho, t.n.ops, t.n.trava), (0.0, [0.0; N_DONOS], [0; N_SINAIS], None));
        assert_eq!(t.n.dias, vec![(dia_de(DIA0), 1.5)]);
        // um negocio do pregao anterior que a DLL reentrega nao volta o dia
        t.ev(em(33, 3), neg(em(18, 0), 1.0));
        assert_eq!(t.n.dia, dia_de(DIA0) + 1);
    }
    #[test]
    fn cada_sinal_tem_a_conta_dele_e_o_win_e_de_um_por_vez() {
        if A == B {
            return; // pede dois sinais
        }
        let mut t = T::novo((9, 3));
        t.sinal(em(10, 0), em(10, 0), 166_500.0);
        t.executa(em(10, 0), 166_500.0);
        t.dono = B;
        assert_eq!(t.sinal(em(10, 0) + 10, em(10, 0) + 20, 166_500.0), 0, "o 1o esta' com o lugar");
        t.anda(em(10, 0) + 29_990, 166_500.0); // fita fresca ao liberar o WIN
        t.fecha(em(10, 0) + 30_000, 166_510.0);
        assert_eq!(t.n.mesas[0].exposicao(), 1, "o 2o esperou a vez dele e entrou");
        t.executa(em(10, 0) + 30_010, 166_500.0);
        assert_eq!((t.n.mesas[0].dono, t.n.ops), (Some(B), std::array::from_fn(|k| i64::from(k == A as usize || k == B as usize))));
        t.fecha(em(10, 1), 166_400.0);
        assert!(t.n.ganho[A as usize] > 0.0 && t.n.ganho[B as usize] < 0.0 && t.n.ganho[N_SINAIS] == 0.0);
        assert_eq!(t.sinal(em(10, 5), em(10, 5), 166_500.0), 1, "o 2o segue negativo: pode de novo");
        t.executa(em(10, 5), 166_500.0);
        t.fecha(em(10, 6), 166_490.0);
        t.dono = A;
        assert_eq!(t.sinal(em(10, 7), em(10, 7), 166_500.0), 0, "o 1o ja' ficou positivo hoje");
    }

    #[test]
    fn um_sinal_desligado_nao_segura_a_fila_dos_outros() {
        if A == B {
            return; // pede dois sinais
        }
        let mut t = T::novo((9, 3));
        t.n.janela[0] = (0, 1);
        t.dono = A;
        assert_eq!(t.sinal(em(10, 0), em(10, 0), 166_500.0), 0, "fora da janela dele");
        t.dono = B;
        assert_eq!(t.sinal(em(10, 0) + 1, em(10, 0) + 2, 166_500.0), 1);
    }

    #[test]
    fn a_regua_desliga_so_o_sinal_dela_avisa_uma_vez_e_o_operador_religa() {
        for d in Dono::SINAIS {
            let i = d as usize;
            let mut n = Nucleo::novo(Ajustes::default());
            let mut f = vec![];
            n.historia = std::array::from_fn(|k| vec![(1, if k == i { -9000.0 } else { 10.0 })]);
            let onda = matches!(d.ficha().unwrap().regua, Regua::Onda { .. });
            n.passar_a_regua(&mut f);
            n.passar_a_regua(&mut f);
            assert_eq!(n.reprovado, std::array::from_fn(|k| onda && k == i), "{}", d.nome());
            assert_eq!(f.len(), usize::from(onda), "avisa uma vez");
            if onda {
                assert_eq!(n.pode_abrir(em(10, 0) * MS, d, Ativo::Win, 1), Err("o sinal esta' desligado (set_sinal_win)"));
                n.religar(d);
                n.passar_a_regua(&mut vec![]);
                assert!(!n.reprovado[i]);
            }
        }
    }

    #[test]
    fn o_negocio_que_sobrou_de_ontem_nao_vira_o_dia() {
        let mut n = Nucleo::novo(Ajustes::default());
        let p = Preparo { u: 3000.0, fechamentos: vec![166_000.0; 1020], troca: false };
        n.preparar(dia_de(DIA0), p);
        let mut t = T { n, out: vec![], fatos: vec![], dono: A };
        // na subida a DLL repete o ultimo negocio do pregao anterior
        for _ in 0..8 {
            t.ev(em(-5, 0), neg(em(-5, 0), 160_000.0));
        }
        assert!(!t.n.comecou() && t.fatos.is_empty());
        t.ev(em(9, 3), neg(em(9, 3), 166_500.0));
        assert_eq!(t.sinal(em(10, 0), em(10, 0), 166_500.0), 1, "o dia comeca inteiro");
    }

    #[test]
    fn revisao_dobra_obedece_perda_no_mesmo_negocio() {
        let mut t = T::novo((9, 3));
        let ms = em(10, 0);
        t.n.aj.pct_liquidacao = 0.002; // R$ 20
        assert_eq!(t.sinal(ms, ms, 166_500.0), 1);
        t.executa(ms + 5, 166_500.0);
        let contra = 166_500.0 - 0.5 * 3000.0 * A.ficha().unwrap().saida.stop;
        t.anda(ms + 10, contra);
        assert_eq!(t.n.trava, Some(Motivo::PerdaDoDia));
        assert!(!t.fatos.iter().any(|f| matches!(f, Fato::Enviou { papel: Papel::Dobra, .. })));
    }

    #[test]
    fn revisao_sinal_enfileirado_sem_fita() {
        for atraso in [4_999, 5_000, 90_000] {
            let mut t = T::novo((9, 3));
            let ms = em(9, 4);
            t.n.pedir((ms - 10_000) * MS, Ativo::Win, OrdemManual::nova(Lado::Venda, 1, 0.0, (ms - 10_000) * MS),
                      &mut t.out, &mut t.fatos);
            t.executa(ms - 9_980, 166_500.0);
            t.n.novos.push(Sinal { dono: B, ms, lado: Lado::Compra, prazo: 0, decisao: ms });
            t.ev(ms, neg(ms, 166_500.0));
            assert_eq!(t.n.fila_sinais.len(), 1);
            let agora = ms + atraso;
            let wdo = Negocio { ms: agora, preco: 5_500.0, qtd: 1, tipo: 2, ..Default::default() };
            t.ev(agora, Evento::Negocio(Ativo::Wdo, wdo)); // a hora do WDO nao libera o WIN
            t.fecha(agora, 166_500.0);
            assert_eq!(t.n.mesas[0].exposicao(), i64::from(atraso < 5_000), "{atraso} ms");
            assert!(t.n.fila_sinais.is_empty());
            if atraso >= 5_000 {
                assert_eq!(t.anda(agora + 1, 166_500.0), 0, "a volta da fita nao ressuscita o sinal");
            }
        }
    }

    /// O operador vendido no WIN e, desde `ms`, um sinal que espera a vez na fila.
    fn com_sinal_na_fila(ms: Ms) -> T {
        let mut t = T::novo((9, 3));
        let antes = (ms - 10_000) * MS;
        t.n.pedir(antes, Ativo::Win, OrdemManual::nova(Lado::Venda, 1, 0.0, antes), &mut t.out, &mut t.fatos);
        t.executa(ms - 9_980, 166_500.0);
        t.n.novos.push(Sinal { dono: B, ms, lado: Lado::Compra, prazo: 0, decisao: ms });
        t.ev(ms, neg(ms, 166_500.0));
        assert_eq!(t.na_fila(), (1, 0));
        t
    }

    #[test]
    fn um_negocio_com_a_hora_errada_nao_apaga_o_sinal_da_fila() {
        // a fita corre; um negocio velho, ou adiante demais, chega no meio dela
        for erro in [-5_000, -6_000, -300_000, 700_000] {
            let ms = em(9, 4);
            let mut t = com_sinal_na_fila(ms);
            t.anda(ms + 1_000, 166_500.0);
            t.ev(ms + 1_010, neg(ms + 1_010 + erro, 166_500.0));
            assert_eq!(t.na_fila(), (1, 0), "{erro} ms");
            t.fecha(ms + 1_020, 166_500.0);
            assert_eq!((t.n.mesas[0].exposicao(), t.na_fila()), (0, (1, 0)), "{erro} ms: o preco dele tambem nao abre");
            assert_eq!(t.anda(ms + 1_030, 166_500.0), 1, "{erro} ms: entra no negocio seguinte");
        }
    }

    #[test]
    fn o_sinal_que_nasce_num_negocio_fora_de_ordem_espera_o_seguinte() {
        let ms = em(9, 4);
        let mut t = T::novo((9, 3));
        t.anda(ms, 166_500.0);
        t.n.novos.push(Sinal { dono: B, ms, lado: Lado::Compra, prazo: 0, decisao: ms });
        assert_eq!(t.anda_fora(ms + 10, ms - 6_000, 166_500.0), 0);
        assert_eq!(t.na_fila(), (1, 0));
        assert_eq!(t.anda(ms + 20, 166_500.0), 1);
    }

    #[test]
    fn com_a_fita_parada_o_sinal_da_fila_cai_em_5_s() {
        // nem o negocio fora de ordem adianta a queda, nem o de hora adiantada a adia
        for hora in [-6_000, 0, 1_000, 540_000] {
            let ms = em(9, 4);
            let mut t = com_sinal_na_fila(ms);
            t.anda(ms + 1_000, 166_500.0);
            t.anda_fora(ms + 1_000, ms + 1_000 + hora, 166_500.0);
            t.ev(ms + 5_999, Evento::Tempo);
            assert_eq!(t.na_fila(), (1, 0), "{hora} ms");
            t.ev(ms + 6_000, Evento::Tempo);
            assert_eq!(t.na_fila(), (0, 1), "{hora} ms");
            t.fecha(ms + 6_010, 166_500.0);
            assert_eq!(t.anda(ms + 6_020, 166_500.0), 0, "{hora} ms: a volta da fita nao ressuscita o sinal");
        }
    }

    #[test]
    fn um_negocio_fora_de_ordem_nao_dobra() {
        let ms = em(10, 0);
        let mut t = T::novo((9, 3));
        assert_eq!(t.sinal(ms, ms, 166_500.0), 1);
        t.executa(ms + 5, 166_500.0);
        let contra = 166_500.0 - 0.5 * 3000.0 * A.ficha().unwrap().saida.stop;
        t.anda(ms + 10, 166_500.0);
        t.anda_fora(ms + 20, ms - 6_000, contra);
        let dobras = |t: &T| t.fatos.iter().filter(|f| matches!(f, Fato::Enviou { papel: Papel::Dobra, .. })).count();
        assert_eq!(dobras(&t), 0);
        t.anda(ms + 30, contra);
        assert_eq!(dobras(&t), 1, "o preco de agora dobra");
    }

    #[test]
    fn a_perna_de_stop_do_sinal_volta_a_bolsa_com_o_livro_alem_dela() {
        // a fita parou; o stop do sinal so' olha o negocio: sem a perna na bolsa, ninguem o tiraria da posicao
        for fim in [EstadoOrdem::Recusada, EstadoOrdem::Cancelada] {
            let mut t = T::novo((9, 3));
            let ms = em(10, 0);
            assert_eq!(t.sinal(ms, ms, 166_500.0), 1);
            t.executa(ms + 5, 166_500.0);
            let stop = t.n.mesas[0].niveis(&t.n.aj).stop.unwrap();
            let perna = |t: &T| t.n.mesas[0].vivas().find(|o| o.papel == Papel::Stop).map(|o| (o.r, o.disparo));
            let (r, _) = perna(&t).unwrap();
            t.ev(ms + 1_000, Evento::Topo(Ativo::Win, stop - 50.0, stop - 45.0));
            t.ev(ms + 1_010, Evento::Ordem(r, Situacao { executada: 0, medio: 0.0, estado: fim }));
            for k in 0..100 {
                t.ev(ms + 1_100 + k * 100, Evento::Topo(Ativo::Win, stop - 50.0, stop - 45.0));
            }
            let nova = perna(&t);
            assert!(nova.is_some_and(|(x, disparo)| x != r && disparo == stop), "{fim:?}: {nova:?}");
        }
    }
}
