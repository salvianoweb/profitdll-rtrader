//! A mesa de um ativo: a unica dona da posicao e das ordens dele. Tres regras seguram tudo:
//!
//! 1. a posicao so' muda com execucao confirmada pela corretora (nunca pelo envio);
//! 2. a saida a mercado so' sai quando nenhuma outra ordem nossa do ativo pode mais executar (senao a soma abriria
//!    posicao ao contrario);
//! 3. sem posicao, nenhuma perna fica viva.
//!
//! O `reconciliar` compara o que existe com o que deveria existir e manda a diferenca. Chamar duas vezes sem nada novo
//! nao manda nada.

use crate::ajustes::Ajustes;
use crate::gestao::{GestaoManual, Niveis, Operacao, Passo, Plano, Protecoes};
use crate::tipos::*;

pub type Ns = i64;
const MS: Ns = 1_000_000;
const S: Ns = 1_000 * MS;

/// Quanto se espera, depois de uma execucao nossa, para acreditar numa posicao diferente na corretora.
const CARENCIA: Ns = 4 * S;
/// Uma ordem que ninguem reconhece pode ser a que esta' saindo agora: so' depois disto a ponte diz que e' de fora.
pub const DE_FORA: Ns = 300 * MS;
/// A execucao de fora que aparece ate' 350 ms depois da nossa saida, do mesmo lado, cruzou com ela: ninguem quis a sobra.
const CRUZA: Ns = DE_FORA + 350 * MS;
/// A diferenca tem de se repetir por este tempo.
const DIFERENCA_FIRME: Ns = 1_500 * MS;
/// Uma perna cancelada por fora: o operador pode estar zerando.
const ESPERA_FORA: Ns = 2 * S;
/// O pedido (cancelar, alterar) sem resposta e' repetido depois disto.
const SEM_RESPOSTA: Ns = S;
const GUARDA_FINAIS: Ns = 60 * S;
/// Quanto se espera a posicao que havia quando o motor caiu e que a corretora ainda nao mostra.
const ESPERA_A_DE_ANTES: Ns = 600 * S;
/// A perna que a bolsa nao confirma menor: depois disto ela se cancela, e a reducao sai com outra no lugar.
const NAO_DESCE: Ns = 3 * S;
/// A saida recusada nao executou, entao repetir nao vende duas vezes: em 250 ms, em 1 s, e depois a cada 60 s.
const REPETE_SAIDA: [Ns; 3] = [250 * MS, S, 60 * S];
/// Uma ordem a mercado sem desfecho: pergunta por ela a cada 2 s; aos 10 s cancela, e se ninguem fala dela vale a posicao da corretora.
/// A que a corretora segue mostrando viva tem 1 min para acabar (no leilao, o tempo dele): depois, vale a posicao tambem.
const PERGUNTA: Ns = 2 * S;
const CALADA: Ns = 10 * S;
const PRESA: Ns = 60 * S;
/// Depois de o servidor de ordens voltar: a posicao que a DLL mostra so' corrige a nossa passado isto ("sem posicao" tambem e' o que ela
/// diz antes de saber).
const ACREDITA: Ns = 5 * S;
/// E a saida e as pernas esperam o que executou na queda: isto, e no maximo `VOLTA.1` por uma leitura da posicao igual a' nossa.
const VOLTA: (Ns, Ns) = (2 * S, 10 * S);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Papel {
    Entrada,
    Dobra,
    Stop,
    Alvo,
    Reducao,
    Saida,
}

impl Papel {
    fn perna(self) -> bool {
        matches!(self, Papel::Stop | Papel::Alvo)
    }
    pub fn nome(self) -> &'static str {
        ["entrada", "dobra", "perna de stop", "perna de alvo", "reducao", "saida"][self as usize]
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Pedido {
    Nenhum,
    Feito(Ns),
    Aceito(Ns),
    Recusado(Ns),
}

#[derive(Clone, Copy, Debug)]
pub struct Ordem {
    pub r: Ref,
    pub papel: Papel,
    pub lado: Lado,
    pub qtd: i64,
    /// 0 = a mercado
    pub preco: f64,
    pub disparo: f64,
    pub executada: i64,
    pub medio: f64,
    pub estado: EstadoOrdem,
    pub enviada: Ns,
    /// quando a corretora falou dela pela ultima vez
    ouvida: Ns,
    /// uma limite do operador vale ate' aqui
    pub expira: Ns,
    fim: Ns,
    cancelar: Pedido,
    cancelar_desde: Ns,
    alterar: Option<(Ns, i64, f64, f64)>,
    alterada: Ns,
    /// desde quando se pede uma quantidade menor sem ninguem confirmar
    descendo: Option<Ns>,
    /// as recusas seguidas da alteracao, e a hora da ultima
    recusas: (u32, Ns),
    /// a posicao dela ja' foi dada como fechada por fora: o que executar nao mexe na conta
    orfa: bool,
    perguntou: Ns,
    /// passou do prazo sem confirmar o cancelamento: nao segura mais a saida
    largada: bool,
}

/// A espera antes de repetir um pedido que a DLL recusou: nos primeiros ms a ordem ainda nao foi aceita; depois, ha' algo errado.
fn repete(comeco: bool) -> Ns {
    if comeco { 5 * MS } else { 50 * MS }
}

impl Ordem {
    pub fn viva(&self) -> bool {
        !self.estado.final_()
    }
    pub fn resta(&self) -> i64 {
        self.qtd - self.executada
    }
}

#[derive(Clone, Copy, Debug)]
struct Saindo {
    desde: Ns,
}

/// O que aconteceu, para o registro, o painel e as contas do dia.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fato {
    Enviou { ativo: Ativo, r: Ref, papel: Papel, lado: Lado, qtd: i64, preco: f64 },
    /// `pedido` = o preco em que a ordem estava (o disparo, num stop; 0 = a mercado)
    Executou { ativo: Ativo, r: Ref, papel: Papel, lado: Lado, qtd: i64, preco: f64, pedido: f64 },
    NaoExecutou { ativo: Ativo, r: Ref, papel: Papel, recusada: bool },
    Saindo { ativo: Ativo, motivo: Motivo, posicao: i64 },
    Fechou { ativo: Ativo, dono: Option<Dono>, reais: f64, contratos: i64, motivo: Option<Motivo> },
    PorFora { ativo: Ativo, antes: i64, agora: i64 },
    Aviso { ativo: Ativo, texto: &'static str },
    /// o sinal saiu da fila sem entrar; `ms` = a hora da bolsa dele
    Barrado { ativo: Ativo, dono: Dono, lado: Lado, ms: Ms, motivo: &'static str },
    /// do negocio do sinal ao da nossa execucao, em ms da hora da bolsa: o primeiro e o ultimo candidato
    Atraso { ativo: Ativo, r: Ref, dono: Dono, papel: Papel, faixa: Option<(Ms, Ms)> },
}

/// O que se sabia da posicao quando o motor caiu.
#[derive(Clone, Copy, Debug)]
pub struct DeAntes {
    /// com o sinal do lado
    pub posicao: i64,
    /// 0 = nao havia posicao, so' uma entrada a caminho
    pub medio: f64,
    pub dono: Option<Dono>,
    /// de um sinal que saiu do motor: fecha
    pub orfa: bool,
    pub protecoes: Protecoes,
    /// o que o trailing e o piso ja' tinham armado (`GestaoManual::armado`), se a posicao e' a mesma
    pub armado: Option<(Option<f64>, bool, bool)>,
    /// a saida em curso, se a posicao e' a mesma
    pub saindo: Option<Motivo>,
}

/// Uma ordem nossa de antes que a corretora ainda mostra viva: o cancelamento ja' foi pedido, e ninguem confirmou.
#[derive(Clone, Copy, Debug)]
pub struct Herdada {
    pub ativo: Ativo,
    pub papel: Papel,
    pub lado: Lado,
    /// a quantidade inteira dela; `executada` ja' esta' na posicao que a corretora mostra
    pub qtd: i64,
    pub preco: f64,
    pub disparo: f64,
    pub executada: i64,
    pub medio: f64,
    pub dono: Option<Dono>,
}

/// O que a mesa precisa de quem a chama.
pub struct Cx<'a> {
    pub agora: Ns,
    pub prox: &'a mut Ref,
    pub aj: &'a Ajustes,
    pub out: &'a mut Vec<Comando>,
    pub fatos: &'a mut Vec<Fato>,
}

/// Entre que precos a posicao sairia pelo livro: nesta faixa de tempo e, se ela durou 1 s inteiro, na de antes.
#[derive(Clone, Copy, Debug)]
struct Faixa {
    /// o sinal da posicao: o comprado sai na compra; o vendido, na venda
    lado: i64,
    desde: Ns,
    visto: Ns,
    antes: Option<(f64, f64)>,
    agora: (f64, f64),
}

/// Ate' quantos passos de preco entre a compra e a venda o livro serve para a conta. No pregao normal
/// e' quase sempre assim.
const SPREAD_NORMAL: f64 = 4.0;

pub struct Mesa {
    pub ativo: Ativo,
    /// > 0 comprado
    pub posicao: i64,
    pub medio: f64,
    pub dono: Option<Dono>,
    ordens: Vec<Ordem>,
    // Antes deste indice so' ha' finais sem alteracao pendente. Uma execucao
    // tardia ainda pode encontra-las por referencia, mas nunca as reabre.
    inicio: usize,
    fim_mais_antigo: Option<Ns>,
    pub op: Option<Operacao>,
    pub manual: GestaoManual,
    pub ultimo: f64,
    /// Livro valido no lugar de um negocio velho, para a protecao do operador. O ultimo negocio continua no retrato.
    marca_livro: Option<(f64, f64)>,
    /// O preco da conta (o flutuante e os limites) com o ultimo negocio velho; `None` = o ultimo negocio.
    conta: Option<f64>,
    faixa: Option<Faixa>,
    pub bid: f64,
    pub ask: f64,
    /// quando o livro chegou pela ultima vez
    pub topo_em: Ns,
    /// o resultado bruto do dia, em R$, e os contratos executados (um por lado)
    pub realizado: f64,
    pub contratos: i64,
    saindo: Option<Saindo>,
    /// quanto o operador pediu para reduzir e ainda nao saiu
    reduzindo: i64,
    no_inicio: (f64, i64),
    motivo: Option<Motivo>,
    ultima_execucao: Ns,
    /// a ordem nossa que fechou a posicao por ultimo: o que executou (com o sinal do lado) e quando
    fechou: (i64, Ns),
    vista: Option<(i64, Ns)>,
    /// o preco medio que a corretora mostrou na ultima leitura
    pub medio_visto: f64,
    difere: Option<(i64, Ns)>,
    /// a posicao que havia na subida e a corretora ainda nao mostrou, e ate' quando se espera por ela
    de_antes: Option<(DeAntes, Ns)>,
    espera_fora: Ns,
    /// o que uma perna orfa executou (com o sinal do lado) e ate' quando isso explica uma posicao na corretora
    residuo: Option<(i64, Ns)>,
    ignora_fora: Ns,
    /// as recusas de cada perna (o stop, o alvo) nesta operacao, e a hora da ultima
    falhas: [(i64, Ns); 2],
    saidas: u32,
    proxima_saida: Ns,
    /// o servidor de ordens esta' fora; e quando ele voltou
    pub(crate) sem_servidor: bool,
    pub(crate) voltou: Ns,
    /// para montar a operacao do sinal no preco executado
    pub plano: Plano,
    /// a hora do ultimo negocio (no WIN, a do relogio)
    pub hora: Ms,
}

impl Mesa {
    pub fn nova(ativo: Ativo) -> Mesa {
        Mesa {
            ativo, posicao: 0, medio: 0.0, dono: None, ordens: Vec::with_capacity(32), inicio: 0, fim_mais_antigo: None, op: None,
            manual: GestaoManual::default(), ultimo: 0.0, marca_livro: None, conta: None, faixa: None, bid: 0.0, ask: 0.0, topo_em: i64::MIN / 2, realizado: 0.0, contratos: 0, saindo: None,
            reduzindo: 0, no_inicio: (0.0, 0), motivo: None, ultima_execucao: i64::MIN / 2, fechou: (0, i64::MIN / 2), vista: None, medio_visto: 0.0, difere: None, de_antes: None,
            espera_fora: i64::MIN / 2, residuo: None, ignora_fora: i64::MIN / 2, falhas: [(0, 0); 2], saidas: 0, proxima_saida: i64::MIN / 2, sem_servidor: false, voltou: i64::MIN / 2,
            plano: Plano::default(), hora: 0,
        }
    }

    // ------------------------------------------------------------------------------------------------ as perguntas
    /// Inclui as finais guardadas para avisos tardios. So' a mesa muda a lista.
    pub fn ordens(&self) -> &[Ordem] {
        &self.ordens
    }

    pub fn vivas(&self) -> impl Iterator<Item = &Ordem> {
        self.ordens[self.inicio..].iter().filter(|o| o.viva())
    }

    /// Nada aberto e nada a caminho.
    pub fn livre(&self) -> bool {
        self.posicao == 0 && self.saindo.is_none() && self.vivas().next().is_none()
    }

    /// O que a corretora mostrou na ultima leitura.
    pub fn vista(&self) -> Option<i64> {
        self.vista.map(|v| v.0)
    }

    pub fn saindo(&self) -> bool {
        self.saindo.is_some()
    }

    /// O motivo da saida em curso.
    pub fn por_que_sai(&self) -> Option<Motivo> {
        self.saindo.and(self.motivo)
    }

    /// A corretora, lida depois da nossa ultima execucao, mostra outra posicao: nada se abre ate' as contas baterem.
    pub fn em_duvida(&self) -> bool {
        self.vista.is_some_and(|(q, t)| t > self.ultima_execucao && q != self.posicao)
    }

    /// Ha' uma ordem mudando a exposicao ou um pedido por responder: quem chama deve dar tempo a' mesa a cada poucos ms.
    pub fn urgente(&self) -> bool {
        self.saindo.is_some() || self.reduzindo > 0
            || self.vivas().any(|o| !o.papel.perna() || o.cancelar != Pedido::Nenhum || o.alterar.is_some() || o.recusas.0 > 0)
    }

    /// A maior posicao que pode existir se tudo o que esta' a caminho executar.
    pub fn exposicao(&self) -> i64 {
        let abre: i64 = self.vivas().filter(|o| matches!(o.papel, Papel::Entrada | Papel::Dobra)).map(Ordem::resta).sum();
        self.posicao.abs() + abre
    }

    fn reais_por_ponto(&self) -> f64 {
        self.ativo.reais_por_ponto() * self.posicao.abs() as f64
    }

    fn marca(&self) -> f64 {
        match self.marca_livro {
            Some((bid, ask)) => if self.posicao > 0 { bid } else { ask },
            None => self.ultimo,
        }
    }

    fn preco_da_conta(&self) -> f64 {
        self.conta.unwrap_or(self.ultimo)
    }

    /// O livro na conta, a partir do preco `de`: ela so' anda ate' onde ele ficou por 1 s inteiro (vale em 1 a 2 s). Um livro aberto, ou
    /// fora do lugar por um instante, travaria o dia num preco em que ninguem negociou.
    fn conta_pelo_livro(&mut self, agora: Ns, de: f64) {
        let (lado, p) = (self.posicao.signum(), if self.posicao > 0 { self.bid } else { self.ask });
        let f = match self.faixa.filter(|f| f.lado == lado && agora - f.visto < S) {
            None => Faixa { lado, desde: agora, visto: agora, antes: None, agora: (p, p) },
            Some(f) if agora - f.desde >= S => Faixa { desde: agora, visto: agora, antes: Some(f.agora), agora: (p, p), ..f },
            Some(f) => Faixa { visto: agora, agora: (f.agora.0.min(p), f.agora.1.max(p)), ..f },
        };
        self.faixa = Some(f);
        self.conta = Some(f.antes.map_or(de, |a| de.clamp(a.0.min(f.agora.0), a.1.max(f.agora.1))));
    }

    pub fn flutuante(&self) -> f64 {
        let preco = self.preco_da_conta();
        if self.posicao == 0 || preco <= 0.0 {
            return 0.0;
        }
        (preco - self.medio) * self.posicao as f64 * self.ativo.reais_por_ponto()
    }

    /// O resultado do dia sem as taxas (com a posicao aberta ao ultimo preco e a taxa de fecha'-la).
    pub fn resultado(&self, custo: f64) -> f64 {
        self.realizado + self.flutuante() - custo * (self.contratos + self.posicao.abs()) as f64
    }

    // ------------------------------------------------------------------------------------------------ os pedidos
    fn mandar(&mut self, cx: &mut Cx, papel: Papel, lado: Lado, qtd: i64, preco: f64, disparo: f64) -> Ref {
        let r = *cx.prox;
        *cx.prox += 1;
        let ativo = self.ativo;
        // o tipo sai do papel, nunca do preco: uma perna jamais vira ordem a mercado
        cx.out.push(match papel {
            Papel::Stop => Comando::Stop { r, ativo, lado, qtd, disparo, limite: preco },
            Papel::Alvo => Comando::Limite { r, ativo, lado, qtd, preco },
            Papel::Entrada if preco > 0.0 => Comando::Limite { r, ativo, lado, qtd, preco },
            _ => Comando::Mercado { r, ativo, lado, qtd },
        });
        self.ordens.push(Ordem {
            r, papel, lado, qtd, preco, disparo, executada: 0, medio: 0.0, estado: EstadoOrdem::Viva, enviada: cx.agora, ouvida: cx.agora,
            expira: Ns::MAX, fim: 0, cancelar: Pedido::Nenhum, cancelar_desde: 0, alterar: None, alterada: cx.agora, descendo: None, recusas: (0, 0), orfa: false, perguntou: cx.agora,
            largada: false,
        });
        let mostra = if disparo > 0.0 { disparo } else { preco };
        cx.fatos.push(Fato::Enviou { ativo, r, papel, lado, qtd, preco: mostra });
        r
    }

    // ------------------------------------------------------------------------------------------------ a subida
    /// A posicao que havia, na subida ou quando a corretora enfim a mostra: `q` a `medio`, com o dono, as protecoes e a saida de antes.
    pub fn assumir(&mut self, cx: &mut Cx, g: DeAntes, q: i64, medio: f64) {
        self.de_antes = None;
        self.dono = g.dono;
        self.ajustar(cx, q, medio);
        if g.orfa || self.dono.is_some_and(Dono::sinal) {
            self.sair(cx, Motivo::Reinicio); // o calculo do dia se perdeu: os sinais nao operam mais hoje
        } else if let Some(x) = g.saindo {
            self.sair(cx, x);
        } else if !g.protecoes.vazia() {
            self.manual.definir(g.protecoes, cx.agora / MS);
            if let Some(armado) = g.armado {
                self.manual.rearmar(armado);
                self.manual.andar((self.medio - g.medio) * Lado::de(q).f());
            }
            self.reconciliar(cx);
        }
    }

    /// A corretora mostra zero, e nada fechou a posicao que havia: ela pode so' nao ter carregado ainda.
    pub fn esperar_a_de_antes(&mut self, cx: &mut Cx, g: DeAntes) {
        self.de_antes = Some((g, cx.agora + ESPERA_A_DE_ANTES));
        if g.medio <= 0.0 {
            return;
        }
        cx.fatos.push(Fato::Aviso { ativo: self.ativo, texto: "*** a corretora ainda nao mostra a posicao que havia: o dono e as protecoes dela ficam guardados por 10 min ***" });
    }
    pub fn de_antes(&self) -> Option<&DeAntes> {
        self.de_antes.as_ref().map(|x| &x.0)
    }
    /// A que se espera, se a corretora mostra `q` e e' do mesmo lado.
    fn e_a_de_antes(&self, q: i64) -> Option<DeAntes> {
        self.de_antes().copied().filter(|g| self.posicao == 0 && q != 0 && g.posicao.signum() == q.signum())
    }

    /// Uma execucao chegou antes de a corretora mostrar a posicao que havia: a conta se faz a partir dela, com as protecoes dela. Devolve
    /// por que o que sobrar fecha, se fecha.
    fn contar_a_de_antes(&mut self, agora: Ns) -> Option<Motivo> {
        let (g, _) = self.de_antes.take().filter(|x| self.posicao == 0 && x.0.medio > 0.0)?;
        (self.no_inicio, self.dono) = ((self.realizado, self.contratos), g.dono.or(Some(Dono::Manual)));
        (self.posicao, self.medio) = (g.posicao, g.medio);
        self.manual.definir(g.protecoes, agora / MS);
        if let Some(armado) = g.armado {
            self.manual.rearmar(armado);
        }
        if g.orfa || g.dono.is_some_and(Dono::sinal) { Some(Motivo::Reinicio) } else { g.saindo }
    }

    /// Entra na mesa como a ordem que e': enquanto puder executar, nao sai outra igual; se executar, conta. O cancelamento se repete.
    pub fn herdar(&mut self, agora: Ns, r: Ref, h: &Herdada) {
        if h.papel == Papel::Entrada && self.livre() {
            self.dono = h.dono.filter(|d| !d.sinal()); // a de um sinal, se executar, fecha: ele nao opera mais hoje
        }
        self.ordens.push(Ordem {
            r, papel: h.papel, lado: h.lado, qtd: h.qtd, preco: h.preco, disparo: h.disparo, executada: h.executada, medio: h.medio,
            // ja' nasce vencida: a subida pediu o cancelamento, e o `reconciliar` insiste ate' ela acabar
            estado: EstadoOrdem::Viva, enviada: agora, ouvida: agora, expira: agora, fim: 0, cancelar: Pedido::Feito(agora), cancelar_desde: agora,
            alterar: None, alterada: agora, descendo: None, recusas: (0, 0), orfa: false, perguntou: agora, largada: false,
        });
    }

    /// Abre ou aumenta. Quem chama ja' conferiu o risco. `limite` = 0: a mercado.
    pub fn entrar(&mut self, cx: &mut Cx, dono: Dono, lado: Lado, qtd: i64, limite: f64) -> Ref {
        if self.livre() {
            if self.de_antes.take().is_some_and(|x| x.0.medio > 0.0) {
                cx.fatos.push(Fato::Aviso { ativo: self.ativo, texto: "*** ordem nova antes de a posicao de antes aparecer: se ela aparecer, volta sem as protecoes ***" });
            }
            self.dono = Some(dono);
            self.no_inicio = (self.realizado, self.contratos);
            self.falhas = [(0, 0); 2];
            self.motivo = None;
        }
        self.mandar(cx, Papel::Entrada, lado, qtd, limite, 0.0)
    }

    /// Tira do livro as entradas a limite que ainda nao executaram; diz quantas.
    pub fn cancelar_entradas(&mut self, cx: &mut Cx) -> usize {
        let vivas = self.ordens[self.inicio..].iter_mut().filter(|o| o.viva() && o.papel == Papel::Entrada && o.preco > 0.0);
        vivas.map(|o| Self::pedir_cancelamento(o, cx.agora, cx.out)).count()
    }

    /// O operador aumentou esta ordem direto na corretora: o que falta executar ja' conta.
    pub fn cresceu(&mut self, r: Ref, mais: i64) {
        if let Some(o) = self.ordens.iter_mut().rev().find(|o| o.r == r && o.viva()) {
            o.qtd += mais;
        }
    }

    pub fn expira(&mut self, r: Ref, quando: Ns) {
        if let Some(o) = self.ordens.iter_mut().rev().find(|o| o.r == r) {
            o.expira = quando;
        }
    }

    pub fn dobrar(&mut self, cx: &mut Cx) {
        if let Some(op) = &mut self.op {
            if !op.dobrou && self.saindo.is_none() {
                op.dobrou = true;
                let (lado, lote) = (op.lado, op.lote);
                self.mandar(cx, Papel::Dobra, lado, lote, 0.0, 0.0);
            }
        }
    }

    /// Passa a sair, sem reconciliar.
    fn vai_sair(&mut self, cx: &mut Cx, motivo: Motivo) {
        self.saindo = Some(Saindo { desde: cx.agora });
        self.motivo = Some(motivo);
        self.reduzindo = 0;
        cx.fatos.push(Fato::Saindo { ativo: self.ativo, motivo, posicao: self.posicao });
    }

    pub fn sair(&mut self, cx: &mut Cx, motivo: Motivo) {
        if self.saindo.is_none() && (self.posicao != 0 || self.vivas().next().is_some()) {
            self.vai_sair(cx, motivo);
            self.reconciliar(cx);
        } else if self.saindo.is_some() && motivo == Motivo::Operador {
            self.tentar_de_novo(cx); // ele mandou de novo: nao espera o minuto da saida recusada
        }
    }

    /// Reduz sem fechar: as pernas descem antes, a ordem sai depois.
    pub fn reduzir(&mut self, cx: &mut Cx, qtd: i64) {
        self.reduzindo += qtd;
        self.reconciliar(cx);
    }

    pub fn proteger(&mut self, cx: &mut Cx, p: crate::gestao::Protecoes, ms: Ms) {
        self.falhas = [(0, 0); 2]; // o nivel pode ser outro: a perna recusada tenta ja'
        self.manual.definir(p, ms);
        self.reconciliar(cx);
    }

    pub fn limpar_protecoes(&mut self, cx: &mut Cx) {
        self.manual = GestaoManual::default();
        self.reconciliar(cx);
    }

    /// O dia novo: as contas do dia do zero. A posicao que atravessou a noite fica.
    pub fn novo_dia(&mut self) {
        (self.realizado, self.contratos, self.no_inicio) = (0.0, 0, (0.0, 0));
    }

    /// A posicao passa ao operador: a saida do sinal deixa de valer.
    pub fn passar_ao_manual(&mut self, cx: &mut Cx) {
        if self.posicao != 0 {
            self.dono = Some(Dono::Manual);
            self.op = None;
            self.reconciliar(cx);
        }
    }

    // ------------------------------------------------------------------------------------------------ os avisos
    /// Um negocio do ativo, com a hora dele no relogio. `true` = o sinal pede a dobra (quem chama confere o risco e chama
    /// `dobrar`).
    pub fn negocio(&mut self, cx: &mut Cx, n: &Negocio, hora: Ms) -> bool {
        let antes = self.preco_da_conta();
        (self.ultimo, self.hora) = (n.preco, hora);
        if self.posicao == 0 && self.ordens.is_empty() {
            return false;
        }
        let velho = cx.agora - n.ms * MS > crate::nucleo::VELHO;
        if self.posicao != 0 && velho && antes > 0.0 && self.livro_normal(cx.agora) {
            self.conta_pelo_livro(cx.agora, antes); // o preco de um negocio velho nao desmente o livro de agora
        } else {
            (self.conta, self.faixa) = (None, None);
        }
        self.marca_livro = (self.posicao != 0 && velho && self.livro_bom(cx.agora)).then_some((self.bid, self.ask));
        let mut dobra = false;
        if self.posicao != 0 && self.saindo.is_none() {
            let lado = Lado::de(self.posicao);
            let preco = self.marca();
            let na_bolsa = self.ganho_na_bolsa(preco);
            let mut sai = self.manual.passo(lado, self.medio, self.reais_por_ponto(), &Negocio { preco, ..*n }, na_bolsa);
            let no_alvo = self.no_alvo(cx.aj);
            if let (None, Some(op)) = (sai, self.op.as_mut()) {
                match op.passo(hora, n.preco, no_alvo) {
                    Passo::Sair(m) => sai = Some(m),
                    Passo::Dobrar => dobra = true,
                    Passo::Nada => {}
                }
            }
            if let Some(m) = sai {
                self.sair(cx, m);
                return false;
            }
        }
        self.reconciliar(cx);
        dobra
    }

    /// O que a operacao do sinal daria se fechasse no alvo, em R$ e com as taxas.
    fn no_alvo(&self, aj: &Ajustes) -> f64 {
        let Some(op) = &self.op else { return 0.0 };
        let sai = op.entrada + op.lado.f() * op.alvo;
        let contratos = self.contratos - self.no_inicio.1 + self.posicao.abs();
        self.realizado - self.no_inicio.0 + (sai - self.medio) * self.posicao as f64 * self.ativo.reais_por_ponto()
            - aj.custo[self.ativo as usize] * contratos as f64
    }

    /// O preco chegou na nossa ordem de ganho que esta' viva na bolsa: o ganho do operador sai por ela, a limite. Cancela'-la
    /// para sair a mercado paga o livro. Dois passos alem do preco dela, ela ja' devia ter executado: o motor sai.
    fn ganho_na_bolsa(&self, preco: f64) -> bool {
        let (s, falta) = (Lado::de(self.posicao).f(), self.posicao.abs());
        self.vivas().any(|o| {
            let passou = (preco - o.alterar.map_or(o.preco, |x| x.2)) * s;
            o.papel == Papel::Alvo && o.cancelar == Pedido::Nenhum && o.resta() >= falta
                && (0.0..2.0 * self.ativo.tick()).contains(&passou)
        })
    }

    /// O livro chegou ha' menos de 1 s, tem os dois lados e nao esta' cruzado.
    pub fn livro_bom(&self, agora: Ns) -> bool {
        self.bid > 0.0 && self.bid < self.ask && agora - self.topo_em < S
    }

    /// O livro bom e sem um buraco entre a compra e a venda.
    fn livro_normal(&self, agora: Ns) -> bool {
        self.livro_bom(agora) && self.ask - self.bid <= SPREAD_NORMAL * self.ativo.tick()
    }

    /// O preco em que a posicao sairia agora pelo livro; `None` = livro velho, vazio ou cruzado (leilao).
    fn executavel(&self, agora: Ns) -> Option<f64> {
        self.livro_bom(agora).then_some(if self.posicao > 0 { self.bid } else { self.ask })
    }

    /// O livro mudou e o ultimo negocio e' velho: a protecao do operador decide pelo preco em que se sai agora.
    pub fn livro(&mut self, cx: &mut Cx) {
        let Some(preco) = self.executavel(cx.agora) else { return };
        self.marca_livro = Some((self.bid, self.ask));
        if self.preco_da_conta() > 0.0 && self.livro_normal(cx.agora) {
            self.conta_pelo_livro(cx.agora, self.preco_da_conta());
        }
        if self.saindo.is_some() {
            return;
        }
        let n = Negocio { ms: cx.agora / 1_000_000, preco, qtd: 0, ..Default::default() };
        let na_bolsa = self.ganho_na_bolsa(preco);
        match self.manual.passo(Lado::de(self.posicao), self.medio, self.reais_por_ponto(), &n, na_bolsa) {
            Some(m) => self.sair(cx, m),
            None => self.reconciliar(cx),
        }
    }

    /// A corretora falou de uma ordem. Pode repetir, atrasar ou chegar fora de ordem: so' o que e' novo conta.
    pub fn ordem(&mut self, cx: &mut Cx, r: Ref, s: Situacao) -> bool {
        let Some(i) = self.ordens.iter().rposition(|o| o.r == r) else { return false };
        let o = &mut self.ordens[i];
        o.ouvida = cx.agora;
        let dq = s.executada - o.executada;
        if dq > 0 {
            let preco = (s.medio * s.executada as f64 - o.medio * o.executada as f64) / dq as f64;
            o.executada = s.executada;
            o.medio = s.medio;
            let o = *o;
            let pedido = if o.disparo > 0.0 { o.disparo } else { o.preco };
            cx.fatos.push(Fato::Executou { ativo: self.ativo, r, papel: o.papel, lado: o.lado, qtd: dq, preco, pedido });
            self.executou(cx, &o, dq, preco);
        }
        let o = &mut self.ordens[i];
        if o.viva() && s.estado.final_() {
            o.estado = s.estado;
            o.fim = cx.agora;
            self.fim_mais_antigo = Some(self.fim_mais_antigo.unwrap_or(o.fim).min(o.fim));
            let o = *o;
            self.terminou(cx, &o);
        }
        self.reconciliar(cx);
        true
    }

    /// Uma execucao na conta: a posicao, o preco medio e o resultado.
    fn somar(&mut self, lado: Lado, qtd: i64, preco: f64) {
        let s = lado.sinal() * qtd;
        if self.posicao == 0 || (self.posicao > 0) == (s > 0) {
            let q = self.posicao.abs() as f64;
            self.outro_medio((self.medio * q + preco * qtd as f64) / (q + qtd as f64));
        } else {
            let fecha = qtd.min(self.posicao.abs());
            self.realizado += (preco - self.medio) * (self.posicao.signum() * fecha) as f64 * self.ativo.reais_por_ponto();
            if qtd > self.posicao.abs() {
                self.medio = preco;
            }
        }
        self.posicao += s;
        self.contratos += qtd;
    }

    /// O preco medio mudou com a posicao aberta: o trailing e o piso armados do operador ficam no preco em que estavam.
    fn outro_medio(&mut self, medio: f64) {
        if self.posicao != 0 {
            self.manual.andar((medio - self.medio) * Lado::de(self.posicao).f());
        }
        self.medio = medio;
    }

    /// Uma execucao chegou, nossa ou do operador. Se o servidor ainda constava como fora, ele esta' voltando: o resto vem atras.
    fn soube(&mut self, agora: Ns) {
        (self.ultima_execucao, self.difere) = (agora, None);
        if self.sem_servidor {
            self.voltou = agora;
        }
    }

    fn executou(&mut self, cx: &mut Cx, o: &Ordem, qtd: i64, preco: f64) {
        self.soube(cx.agora);
        if o.orfa {
            // ou e' ela que explica a posicao que sumiu, ou abriu uma: a proxima leitura da corretora diz
            self.residuo = Some((o.lado.sinal() * o.executada, cx.agora + 10 * S));
            cx.fatos.push(Fato::Aviso { ativo: self.ativo, texto: "perna executou depois de a posicao fechar por fora" });
            return;
        }
        let fecha = self.contar_a_de_antes(cx.agora);
        let antes = self.posicao;
        self.somar(o.lado, qtd, preco);
        if antes == 0 {
            self.manual.recomecar();
        }
        if self.posicao == 0 {
            self.fechou = (o.lado.sinal() * o.executada, cx.agora);
        }
        if !matches!(o.papel, Papel::Entrada | Papel::Dobra) && self.posicao != 0 && antes.signum() != self.posicao.signum() {
            // uma ordem de fechar abriu posicao (a que ela fechava ja' tinha saido por outro caminho): ninguem a quer
            self.dono = None;
            self.op = None;
            self.manual = GestaoManual::default();
            return;
        }
        if let Some(x) = fecha.filter(|_| self.posicao != 0) {
            self.vai_sair(cx, x); // quem chamou reconcilia
        }
        match o.papel {
            Papel::Entrada if self.dono.is_some_and(Dono::sinal) => match &mut self.op {
                Some(op) if !op.dobrou => {
                    op.entrada = o.medio;
                    op.lote = o.executada;
                }
                Some(_) => {}
                None => {
                    let ficha = self.dono.and_then(Dono::ficha);
                    self.op = ficha.map(|f| Operacao::nova(&f.saida, self.plano, o.lado, o.medio, o.executada, self.hora));
                }
            },
            Papel::Stop | Papel::Alvo if self.saindo.is_none() => {
                let trailing = self.op.is_some_and(|op| op.armado || op.passou) || self.manual.trail_armado;
                self.motivo = Some(match o.papel {
                    Papel::Alvo => Motivo::Alvo,
                    _ if trailing => Motivo::Trailing,
                    _ => Motivo::Stop,
                });
            }
            _ => {}
        }
    }

    fn terminou(&mut self, cx: &mut Cx, o: &Ordem) {
        if o.estado == EstadoOrdem::Executada || o.executada >= o.qtd {
            if o.papel == Papel::Saida {
                self.saidas = 0;
            }
            return;
        }
        let recusada = o.estado == EstadoOrdem::Recusada;
        cx.fatos.push(Fato::NaoExecutou { ativo: self.ativo, r: o.r, papel: o.papel, recusada });
        if o.papel.perna() {
            if recusada {
                let f = &mut self.falhas[(o.papel == Papel::Alvo) as usize];
                *f = (f.0 + 1, cx.agora);
                if f.0 == cx.aj.oco_max_falhas {
                    cx.fatos.push(Fato::Aviso { ativo: self.ativo, texto: "perna recusada: o nivel dela fica no motor, e ela tenta de novo a cada minuto" });
                }
            } else if o.cancelar == Pedido::Nenhum && !o.orfa {
                self.espera_fora = cx.agora + ESPERA_FORA;
                cx.fatos.push(Fato::Aviso { ativo: self.ativo, texto: "perna cancelada por fora: espera a posicao" });
            }
        }
        if o.papel == Papel::Saida && o.cancelar != Pedido::Nenhum && !recusada {
            self.proxima_saida = cx.agora; // ela parou no livro e nos a cancelamos: a outra vai ja'
        } else if o.papel == Papel::Saida {
            // com o servidor de ordens fora nao adianta insistir: e' a volta dele que solta a saida
            let n = if self.sem_servidor { 2 } else { self.saidas.min(2) as usize };
            self.proxima_saida = cx.agora + REPETE_SAIDA[n];
            self.saidas += 1;
            if self.saidas == 3 {
                cx.fatos.push(Fato::Aviso { ativo: self.ativo, texto: "a saida foi recusada 3 vezes: nova tentativa em 60 s" });
            }
        }
    }

    pub fn cancelamento(&mut self, cx: &mut Cx, r: Ref, aceito: bool) -> bool {
        let Some(o) = self.ordens.iter_mut().rev().find(|o| o.r == r) else { return false };
        if o.viva() {
            o.cancelar = if aceito { Pedido::Aceito(cx.agora) } else { Pedido::Recusado(cx.agora) };
        }
        self.reconciliar(cx);
        true
    }

    pub fn alteracao(&mut self, cx: &mut Cx, r: Ref, aceita: bool) -> bool {
        let Some(o) = self.ordens.iter_mut().rev().find(|o| o.r == r) else { return false };
        if let Some((_, qtd, preco, disparo)) = o.alterar.take() {
            if aceita {
                (o.qtd, o.preco, o.disparo) = (qtd, preco, disparo);
            }
            o.recusas = if aceita { (0, 0) } else { (o.recusas.0 + 1, cx.agora) };
            // o cancelamento que esta alteracao barrava pode ir agora
            if let Pedido::Recusado(_) = o.cancelar {
                o.cancelar = Pedido::Recusado(i64::MIN / 2);
            }
        }
        self.reconciliar(cx);
        true
    }

    /// A bolsa recusou tarde uma alteracao que ja' valia como feita: a ordem e' a que ela mostra, e o reconciliar altera de novo.
    pub fn na_bolsa(&mut self, cx: &mut Cx, r: Ref, qtd: i64, preco: f64, disparo: f64) -> bool {
        let Some(o) = self.ordens.iter_mut().rev().find(|o| o.r == r) else { return false };
        if o.viva() && o.preco > 0.0 && o.alterar.is_none() && (o.qtd, o.preco, o.disparo) != (qtd, preco, disparo) {
            (o.qtd, o.preco, o.disparo) = (qtd, preco, disparo);
            o.recusas = (o.recusas.0 + 1, cx.agora);
        }
        self.reconciliar(cx);
        true
    }

    /// A posicao que a corretora mostra. So' vale contra a nossa quando nada nosso esta' a caminho e a diferenca se
    /// repete: a leitura anda atras da execucao.
    pub fn corretora(&mut self, cx: &mut Cx, q: i64, medio: f64, leilao: bool) {
        self.vista = Some((q, cx.agora));
        self.medio_visto = medio;
        let (agora, posicao) = (cx.agora, self.posicao);
        if self.sem_servidor || agora - self.voltou < ACREDITA {
            self.difere = None;
            self.reconciliar(cx);
            return;
        }
        // a que a corretora ainda diz viva nao esta' calada: essa se cancela (`reconciliar`)
        let calada = |o: &Ordem| o.viva() && o.preco == 0.0 && agora - o.enviada >= CALADA
            && (agora - o.ouvida >= CALADA || !leilao && agora - o.enviada >= PRESA || q - posicao == o.lado.sinal() * o.resta());
        if let Some(i) = self.ordens.iter().position(calada) {
            // ninguem disse o que houve com ela: a posicao da corretora diz. Se ela ainda existir, nao pode executar depois
            cx.out.push(Comando::Cancelar { r: self.ordens[i].r });
            self.ordens[i].cancelar = Pedido::Nenhum;
            let o = self.ordens[i];
            let executou = q - posicao == o.lado.sinal() * o.resta();
            let preco = if executou && medio > 0.0 && posicao == 0 { medio } else { self.ultimo };
            let s = if executou {
                let ja = o.executada as f64;
                Situacao { executada: o.qtd, medio: (o.medio * ja + preco * (o.qtd as f64 - ja)) / o.qtd as f64,
                           estado: EstadoOrdem::Executada }
            } else {
                Situacao { executada: o.executada, medio: o.medio, estado: EstadoOrdem::Cancelada }
            };
            cx.fatos.push(Fato::Aviso { ativo: self.ativo, texto: "ordem sem resposta: vale a posicao da corretora" });
            self.ordem(cx, o.r, s);
            return;
        }
        let a_caminho = self.vivas().any(|o| !o.papel.perna() && o.preco == 0.0);
        if q == self.posicao || a_caminho || cx.agora - self.ultima_execucao < CARENCIA {
            self.difere = None;
            self.reconciliar(cx);
            return;
        }
        if self.e_a_de_antes(q).is_some_and(|g| g.posicao == q) {
            self.difere = None;
            return self.por_fora(cx, q, medio); // a mesma, inteira: nao precisa se repetir
        }
        match self.difere {
            Some((v, desde)) if v == q => {
                if cx.agora - desde >= DIFERENCA_FIRME {
                    self.difere = None;
                    self.por_fora(cx, q, medio);
                }
            }
            _ => self.difere = Some((q, cx.agora)),
        }
        self.reconciliar(cx);
    }

    /// O operador executou pelo Desktop ou pelo celular: entra na conta na hora, com o preco dele.
    pub fn fora(&mut self, cx: &mut Cx, lado: Lado, qtd: i64, preco: f64) {
        if cx.agora < self.ignora_fora || qtd <= 0 {
            return; // a leitura da posicao acabou de contar esta execucao
        }
        let fecha = self.contar_a_de_antes(cx.agora);
        let antes = self.posicao;
        let abrindo = self.vivas().any(|o| matches!(o.papel, Papel::Entrada | Papel::Dobra));
        let cruzou = antes == 0 && !abrindo && self.cruzou(cx.agora, lado.sinal() * qtd);
        if antes == 0 && !cruzou && !cx.aj.adota() {
            cx.fatos.push(Fato::Aviso { ativo: self.ativo, texto: "posicao de fora do motor, e a adocao esta' desligada" });
            return;
        }
        if self.livre() {
            self.no_inicio = (self.realizado, self.contratos);
        }
        self.somar(lado, qtd, preco);
        self.soube(cx.agora);
        cx.fatos.push(Fato::PorFora { ativo: self.ativo, antes, agora: self.posicao });
        if cruzou {
            self.dono = None; // o reconciliar fecha a sobra
        } else if self.posicao == 0 {
            self.motivo = Some(Motivo::Operador);
        } else if antes.signum() != self.posicao.signum() && self.saindo.is_none() {
            // a limite dele que espera no livro, do mesmo lado, traz as protecoes que ele pediu: valem para esta posicao
            let espera = antes == 0 && self.dono == Some(Dono::Manual)
                && self.vivas().any(|o| o.papel == Papel::Entrada && o.lado == lado);
            self.dono = Some(Dono::Manual);
            self.op = None;
            if espera {
                self.manual.recomecar();
            } else {
                self.manual = GestaoManual::default();
            }
        } else if let Some(x) = fecha {
            self.vai_sair(cx, x);
        }
        self.reconciliar(cx);
    }

    /// Zerados por uma ordem nossa, aparece esta posicao do mesmo lado dela: foi o operador que fechou a mesma, e as duas se cruzaram.
    /// Na volta do servidor de ordens os avisos chegam espalhados.
    fn cruzou(&self, agora: Ns, posicao: i64) -> bool {
        let (q, quando) = self.fechou;
        let prazo = if agora - self.voltou < VOLTA.1 { VOLTA.1 } else { CRUZA };
        agora - quando <= prazo && q * posicao.signum() >= posicao.abs()
    }

    /// A leitura da corretora mostra outra posicao, e nenhum aviso explicou: a conta dela vale.
    fn por_fora(&mut self, cx: &mut Cx, q: i64, medio: f64) {
        if let Some(mut g) = self.e_a_de_antes(q) {
            if g.posicao != q {
                (g.armado, g.saindo) = (None, None);
            }
            cx.fatos.push(Fato::Aviso { ativo: self.ativo, texto: "a posicao que havia na subida apareceu: volta com o dono e as protecoes dela" });
            return self.assumir(cx, g, q, if medio > 0.0 { medio } else { g.medio });
        }
        self.de_antes = None;
        cx.fatos.push(Fato::PorFora { ativo: self.ativo, antes: self.posicao, agora: q });
        self.ignora_fora = cx.agora + 10 * S;
        let preco = if self.ultimo > 0.0 { self.ultimo } else { self.medio };
        let mudou_de_lado = q != 0 && self.posicao != 0 && (q > 0) != (self.posicao > 0);
        if q == 0 || mudou_de_lado || q.abs() < self.posicao.abs() {
            let fica = if mudou_de_lado { 0 } else { q };
            let saiu = self.posicao - fica;
            self.realizado += (preco - self.medio) * saiu as f64 * self.ativo.reais_por_ponto();
            self.contratos += saiu.abs();
            self.posicao = fica;
        }
        if self.posicao == 0 {
            for o in self.ordens[self.inicio..].iter_mut().filter(|o| o.viva()) {
                o.orfa = true;
            }
            self.motivo = Some(Motivo::Operador);
            self.encerrar(cx);
        }
        if q == self.posicao {
            return;
        }
        if self.posicao == 0 {
            // a posicao que uma perna orfa abriu, ou a sobra de um cruzamento, nao e' de ninguem: a reconciliacao a fecha. Qualquer
            // outra e' do operador
            let sobra = self.residuo.is_some_and(|(x, ate)| x == q && cx.agora < ate) || self.cruzou(cx.agora, q);
            if !sobra && !cx.aj.adota() {
                cx.fatos.push(Fato::Aviso { ativo: self.ativo, texto: "posicao de fora do motor, e a adocao esta' desligada" });
                return;
            }
            self.no_inicio = (self.realizado, self.contratos);
            self.dono = if sobra { None } else { Some(Dono::Manual) };
        }
        self.contratos += (q - self.posicao).abs();
        self.outro_medio(if medio > 0.0 { medio } else { preco });
        self.posicao = q;
    }

    /// O operador diz qual e' a posicao (nao manda ordem).
    pub fn ajustar(&mut self, cx: &mut Cx, q: i64, medio: f64) {
        self.saindo = None;
        if q == 0 {
            self.posicao = 0;
            self.encerrar(cx);
        } else {
            if self.posicao == 0 {
                self.no_inicio = (self.realizado, self.contratos);
            }
            self.dono = self.dono.or(Some(Dono::Manual));
            if medio > 0.0 {
                self.outro_medio(medio);
            }
            self.posicao = q;
        }
        self.reconciliar(cx);
    }

    // ------------------------------------------------------------------------------------------------ a reconciliacao
    fn encerrar(&mut self, cx: &mut Cx) {
        let contratos = self.contratos - self.no_inicio.1;
        if contratos > 0 {
            cx.fatos.push(Fato::Fechou {
                ativo: self.ativo, dono: self.dono, reais: self.realizado - self.no_inicio.0, contratos,
                motivo: self.motivo,
            });
        }
        self.no_inicio = (self.realizado, self.contratos);
        self.medio = 0.0;
        (self.marca_livro, self.conta, self.faixa) = (None, None, None);
        self.dono = None;
        self.op = None;
        self.manual = GestaoManual::default();
        self.saindo = None;
        self.reduzindo = 0;
        self.motivo = None;
        self.esquecer_as_recusas();
    }

    fn esquecer_as_recusas(&mut self) {
        (self.falhas, self.saidas, self.proxima_saida) = ([(0, 0); 2], 0, i64::MIN / 2);
    }

    /// As recusas de ate' aqui nao contam mais: a saida e as pernas vao de novo agora.
    pub fn tentar_de_novo(&mut self, cx: &mut Cx) {
        self.esquecer_as_recusas();
        self.reconciliar(cx);
    }

    /// O servidor de ordens caiu: ate' ele voltar, a posicao que a DLL mostra pode ser a de quem ainda nao sabe.
    pub fn servidor_caiu(&mut self) {
        self.sem_servidor = true;
    }

    /// O servidor de ordens, ou uma corretora por ele, voltou. O que foi recusado vai de novo; mas o que executou na queda ainda pode
    /// estar por chegar.
    pub fn servidor_voltou(&mut self, cx: &mut Cx) {
        if std::mem::take(&mut self.sem_servidor) || self.saidas > 0 {
            self.voltou = cx.agora;
        }
        self.tentar_de_novo(cx);
    }

    fn espera_a_volta(&self, agora: Ns) -> bool {
        let confere = self.vista.is_some_and(|(q, t)| t > self.voltou && q == self.posicao);
        agora - self.voltou < if confere { VOLTA.0 } else { VOLTA.1 }
    }

    /// Pede o cancelamento, uma vez; o recusado e' repetido a cada 5 ms (50 ms depois de 200 ms).
    fn pedir_cancelamento(o: &mut Ordem, agora: Ns, out: &mut Vec<Comando>) {
        let espera = match o.cancelar {
            Pedido::Nenhum => {
                o.cancelar_desde = agora;
                false
            }
            Pedido::Feito(t) | Pedido::Aceito(t) => agora - t < SEM_RESPOSTA,
            Pedido::Recusado(t) => {
                agora.saturating_sub(t) < repete(agora - o.cancelar_desde < 200 * MS)
            }
        };
        if !espera {
            o.cancelar = Pedido::Feito(agora);
            out.push(Comando::Cancelar { r: o.r });
        }
    }

    pub fn reconciliar(&mut self, cx: &mut Cx) {
        let agora = cx.agora;
        // Ordens podem terminar fora de sequencia. Recalcula a fronteira
        // quando a primeira final vence, sem presumir que as demais venceram.
        if self.fim_mais_antigo.is_some_and(|fim| agora - fim >= GUARDA_FINAIS) {
            self.ordens.retain(|o| o.viva() || agora - o.fim < GUARDA_FINAIS);
            self.fim_mais_antigo = self.ordens.iter().filter(|o| !o.viva()).map(|o| o.fim).min();
            self.inicio = 0;
        }
        while let Some(o) = self.ordens.get(self.inicio) {
            if o.viva() || o.alterar.is_some() {
                break;
            }
            self.inicio += 1;
        }
        if let Some((g, _)) = self.de_antes.filter(|x| agora >= x.1) {
            self.de_antes = None;
            if g.medio > 0.0 {
                cx.fatos.push(Fato::Aviso { ativo: self.ativo, texto: "a posicao que havia na subida nao apareceu em 10 min: nao se espera mais por ela" });
            }
        }
        for o in self.ordens[self.inicio..].iter_mut() {
            if o.alterar.is_some_and(|(t, ..)| agora - t >= SEM_RESPOSTA) {
                o.alterar = None; // sem resposta: a proxima passada compara e manda de novo
            }
            if o.viva() && agora >= o.expira {
                Self::pedir_cancelamento(o, agora, cx.out);
            }
            let espera = o.preco == 0.0 || o.cancelar != Pedido::Nenhum;
            if o.viva() && espera && agora - o.enviada.max(o.perguntou) >= PERGUNTA {
                o.perguntou = agora;
                cx.out.push(Comando::Consultar { r: o.r });
                if o.preco == 0.0 && agora - o.enviada >= CALADA {
                    // ela pode estar parada no livro, e outra por cima venderia duas vezes: esta acaba antes
                    if o.cancelar == Pedido::Nenhum {
                        cx.fatos.push(Fato::Aviso { ativo: self.ativo, texto: "ordem a mercado viva ha' 10 s: cancelando; outra so' vai quando ela acabar" });
                    }
                    o.cancelar = Pedido::Feito(agora);
                    cx.out.push(Comando::Cancelar { r: o.r });
                }
            }
        }
        if self.posicao != 0 && self.dono.is_none() && self.saindo.is_none() {
            self.saindo = Some(Saindo { desde: agora });
            self.motivo = Some(Motivo::Residuo);
            cx.fatos.push(Fato::Saindo { ativo: self.ativo, motivo: Motivo::Residuo, posicao: self.posicao });
        }
        if self.posicao == 0 {
            let saindo = self.saindo.is_some();
            for o in self.ordens[self.inicio..].iter_mut().filter(|o| o.viva() && (o.papel.perna() || saindo && o.preco > 0.0)) {
                Self::pedir_cancelamento(o, agora, cx.out);
            }
            if self.vivas().all(|o| o.papel.perna()) && (self.dono.is_some() || saindo) {
                self.encerrar(cx);
            }
            return;
        }
        if let Some(s) = self.saindo {
            self.levar_a_saida(cx, s);
        } else {
            self.manter_pernas(cx);
        }
    }

    /// A corretora mostra MENOS do que a nossa conta, numa leitura recente, com o servidor no ar e sem execucao nossa ha' pouco (a
    /// leitura anda atras dela): outro ja' fechou, e o aviso esta' vindo (~300 ms). Acaba com ele, com a leitura firme, ou em 3 s sem
    /// outra leitura.
    fn outro_ja_fechou(&self, agora: Ns) -> bool {
        !self.sem_servidor && agora - self.voltou >= ACREDITA
            && self.vista.is_some_and(|(q, t)| agora - t < 3 * S && t.saturating_sub(self.ultima_execucao) >= CARENCIA
                                               && q * self.posicao.signum() < self.posicao.abs())
    }

    fn levar_a_saida(&mut self, cx: &mut Cx, s: Saindo) {
        let agora = cx.agora;
        for o in self.ordens[self.inicio..].iter_mut().filter(|o| o.viva() && o.preco > 0.0) {
            Self::pedir_cancelamento(o, agora, cx.out);
        }
        // a corretora ja' mostra a posicao fora: a execucao vem; esperar e' melhor que vender duas vezes
        let ja_saiu = self.vista.is_some_and(|(q, t)| t > s.desde && agora - t < 3 * S && q != self.posicao);
        if self.vivas().any(|o| !o.largada) {
            let passou = agora - s.desde >= (cx.aj.oco_cancel_espera_s * S as f64) as Ns;
            let so_pernas = self.vivas().all(|o| o.preco > 0.0);
            if !(passou && so_pernas && !ja_saiu) {
                return;
            }
            for o in self.ordens[self.inicio..].iter_mut().filter(|o| o.viva()) {
                o.largada = true;
            }
            cx.fatos.push(Fato::Aviso { ativo: self.ativo, texto: "cancelamento sem confirmacao no prazo: a saida vai a mercado" });
        }
        if agora >= self.proxima_saida && !(ja_saiu && agora - s.desde >= S) && !self.outro_ja_fechou(agora) && !self.espera_a_volta(agora) {
            self.mandar(cx, Papel::Saida, Lado::de(self.posicao).oposto(), self.posicao.abs(), 0.0, 0.0);
        }
    }

    pub fn niveis(&self, aj: &Ajustes) -> Niveis {
        let lado = Lado::de(self.posicao);
        let do_sinal = self.op.map_or(Niveis::default(), |op| op.niveis(self.no_alvo(aj)));
        do_sinal.junto(self.manual.niveis(lado, self.medio, self.reais_por_ponto()), lado).no_tick(lado, self.ativo.tick())
    }

    fn manter_pernas(&mut self, cx: &mut Cx) {
        let agora = cx.agora;
        let lado = Lado::de(self.posicao);
        let s = lado.f();
        let reduz_viva: i64 = self.vivas().filter(|o| o.papel == Papel::Reducao).map(Ordem::resta).sum();
        let qtd = self.posicao.abs() - self.reduzindo - reduz_viva;
        let nv = if cx.aj.oco_ligado { self.niveis(cx.aj) } else { Niveis::default() };
        let entrando = self.vivas().any(|o| matches!(o.papel, Papel::Entrada | Papel::Dobra) && o.preco == 0.0);
        // no passo de preco: fora dele a corretora recusaria a perna
        let tick = self.ativo.tick();
        let folga = (cx.aj.oco_folga_stop_reais / self.ativo.reais_por_ponto() / tick - 1e-9).ceil() * tick;
        let minimo = (cx.aj.oco_alterar_min_s * S as f64) as Ns;
        let espera = self.espera_a_volta(agora);
        // o preco que tira a posicao: o sinal so' olha o negocio; o operador, tambem o livro
        let decide = if self.op.is_some() { self.ultimo } else { self.marca() };
        for papel in [Papel::Stop, Papel::Alvo] {
            // um nivel em zero ou abaixo nao existe na bolsa: fica so' com o motor
            let nivel = if papel == Papel::Stop { nv.stop } else { nv.alvo }.filter(|x| *x > 0.0);
            // o stop que o preco ja' passou nao vai a' corretora: o motor sai neste negocio
            let passou = papel == Papel::Stop && decide > 0.0 && nivel.is_some_and(|x| (decide - x) * s <= 0.0);
            let precos = |x: f64| if papel == Papel::Stop { ((x - s * folga).max(tick), x) } else { (x, 0.0) };
            let viva = self.ordens[self.inicio..].iter_mut().find(|o| o.viva() && o.papel == papel);
            match (viva, nivel) {
                (None, Some(x)) => {
                    // recusada demais: uma tentativa por minuto, e a outra perna segue como esta'
                    let (n, em) = self.falhas[(papel == Papel::Alvo) as usize];
                    let pode = qtd > 0 && !passou && !espera && agora >= self.espera_fora && (n < cx.aj.oco_max_falhas || agora - em >= 60 * S)
                        && !(entrando && agora - self.ultima_execucao < S);
                    if pode {
                        let (preco, disparo) = precos(x);
                        self.mandar(cx, papel, lado.oposto(), qtd, preco, disparo);
                    }
                }
                (None, None) => {}
                (Some(o), None) => Self::pedir_cancelamento(o, agora, cx.out),
                (Some(o), Some(x)) => {
                    let (preco, disparo) = precos(x);
                    let igual_preco = o.preco == preco && o.disparo == disparo;
                    if o.resta() <= qtd {
                        o.descendo = None;
                    } else if o.descendo.is_some_and(|t| agora - t >= NAO_DESCE) && o.cancelar == Pedido::Nenhum {
                        // com a quantidade de antes, ele ainda pode executar mais do que vai sobrar
                        cx.fatos.push(Fato::Aviso { ativo: self.ativo, texto: "a bolsa nao confirmou a perna menor em 3 s: cancelando, e vai outra no lugar" });
                        Self::pedir_cancelamento(o, agora, cx.out);
                    }
                    if o.cancelar != Pedido::Nenhum || o.lado == lado || qtd <= 0
                        || o.executada > 0 && o.resta() != qtd
                    {
                        Self::pedir_cancelamento(o, agora, cx.out);
                    } else if igual_preco && o.resta() == qtd {
                        o.recusas = (0, 0);
                    } else if o.alterar.is_none() && (o.recusas.0 == 0 || agora - o.recusas.1 >= repete(o.recusas.0 < 40)) {
                        // a quantidade muda na hora (com a entrada ainda executando, so' para menos); o preco, no
                        // intervalo minimo entre alteracoes
                        let segura = qtd > o.resta() && entrando;
                        if qtd != o.resta() && !segura || agora - o.alterada >= minimo {
                            let (np, nd) = if passou { (o.preco, o.disparo) } else { (preco, disparo) };
                            let nq = if segura { o.qtd } else { o.executada + qtd };
                            if (nq, np, nd) != (o.qtd, o.preco, o.disparo) {
                                if nq < o.qtd {
                                    o.descendo = o.descendo.or(Some(agora));
                                }
                                o.alterar = Some((agora, nq, np, nd));
                                o.alterada = agora;
                                cx.out.push(Comando::Alterar { r: o.r, qtd: nq, preco: np, disparo: nd });
                            }
                        }
                    }
                }
            }
        }
        if self.reduzindo > 0 && self.vivas().filter(|o| o.papel.perna()).all(|o| o.resta() <= qtd && o.alterar.is_none()) {
            // uma perna pode ter executado na espera, ou outra reducao estar a caminho: nunca mais do que resta
            let q = std::mem::take(&mut self.reduzindo).min(self.posicao.abs() - reduz_viva);
            if q > 0 {
                self.mandar(cx, Papel::Reducao, lado.oposto(), q, 0.0, 0.0);
            }
        }
    }
}
