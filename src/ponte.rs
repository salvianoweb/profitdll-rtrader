//! Entre o motor e a corretora: o `Executor` manda o que o motor decidiu, e as `Ordens` contam ao motor o que aconteceu com
//! cada ordem e com a posicao. Cada um na sua thread, os dois pelo mesmo `Mapa`.

use crate::comandos::Externo;
use crate::dll::{estado, recusou, Aviso, Ficha, Mao, NaConta, Tipo};
use crate::mapa::{Mapa, Pedido};
use crate::mesa::{Ns, DE_FORA};
use crate::motor::{enviar, proximo, Entrada, Ordem, Saida};
use crate::registro::{Enviada, Nota};
use crate::tipos::*;
use crate::vigia::DeFora;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering::Relaxed};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

const MS: Ns = 1_000_000;
const S: Ns = 1_000 * MS;
/// A alteracao aceita pela DLL e que a corretora nao recusou: depois disto vale como feita.
const ALTERADA: Ns = 500 * MS;
/// O envio que levantou uma excecao: por quanto tempo se procura a ordem que ele pode ter deixado.
const PERDIDA: Ns = 3 * S;

/// O que se faz com uma conta. Ao vivo e' a `Mao` da DLL; nos testes, uma corretora de mentira.
pub trait Conta: Send {
    /// `Ok(id)`; `Err(Some(codigo))` = recusada, nada saiu; `Err(None)` = uma excecao: pode ter saido
    fn enviar(&self, a: Ativo, lado: Lado, qtd: i64, tipo: Tipo) -> Result<i64, Option<i64>>;
    fn cancelar(&self, local: i64) -> Result<(), String>;
    fn alterar(&self, local: i64, qtd: i64, preco: f64, disparo: f64) -> Result<(), String>;
    fn ordem(&self, local: i64) -> Option<Ficha>;
    fn ordens(&self) -> Vec<Ficha>;
    fn posicao(&self, a: Ativo) -> Option<NaConta>;
}
impl Conta for Mao {
    fn enviar(&self, a: Ativo, lado: Lado, qtd: i64, tipo: Tipo) -> Result<i64, Option<i64>> {
        Mao::enviar(self, a, lado, qtd, tipo)
    }
    fn cancelar(&self, local: i64) -> Result<(), String> {
        Mao::cancelar(self, local)
    }
    fn alterar(&self, local: i64, qtd: i64, preco: f64, disparo: f64) -> Result<(), String> {
        Mao::alterar(self, local, qtd, preco, disparo)
    }
    fn ordem(&self, local: i64) -> Option<Ficha> {
        Mao::ordem(self, local)
    }
    fn ordens(&self) -> Vec<Ficha> {
        Mao::ordens(self)
    }
    fn posicao(&self, a: Ativo) -> Option<NaConta> {
        Mao::posicao(self, a).ok()
    }
}

pub fn trancar<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

// ------------------------------------------------------------------------------------------------ quem envia
/// Desde quando a chamada de quem envia, e a de quem ouve, esta' dentro da DLL (0 = nenhuma): se prender, o vigia ve.
pub static ENVIANDO: AtomicI64 = AtomicI64::new(0);
pub static OUVINDO: AtomicI64 = AtomicI64::new(0);

/// Uma conta que marca em `desde` a hora em que cada chamada entrou na DLL, e apaga a marca quando ela volta.
pub struct Marcada<C: Conta> {
    pub conta: C,
    pub desde: &'static AtomicI64,
    pub agora: fn() -> Ns,
}
impl<C: Conta> Marcada<C> {
    fn na_dll<R>(&self, f: impl FnOnce(&C) -> R) -> R {
        self.desde.store((self.agora)(), Relaxed);
        let r = f(&self.conta);
        self.desde.store(0, Relaxed);
        r
    }
}
impl<C: Conta> Conta for Marcada<C> {
    fn enviar(&self, a: Ativo, lado: Lado, qtd: i64, tipo: Tipo) -> Result<i64, Option<i64>> {
        self.na_dll(|c| c.enviar(a, lado, qtd, tipo))
    }
    fn cancelar(&self, local: i64) -> Result<(), String> {
        self.na_dll(|c| c.cancelar(local))
    }
    fn alterar(&self, local: i64, qtd: i64, preco: f64, disparo: f64) -> Result<(), String> {
        self.na_dll(|c| c.alterar(local, qtd, preco, disparo))
    }
    fn ordem(&self, local: i64) -> Option<Ficha> {
        self.na_dll(|c| c.ordem(local))
    }
    fn ordens(&self) -> Vec<Ficha> {
        self.na_dll(C::ordens)
    }
    fn posicao(&self, a: Ativo) -> Option<NaConta> {
        self.na_dll(|c| c.posicao(a))
    }
}

/// O operador mandou parar (0) ou trocar de conta (`OUTRA_CONTA`, `TROCAR`).
pub struct Fim {
    pub codigo: i32,
    pub motivo: String,
    pub conta: Option<String>,
}

pub struct Executor<C: Conta> {
    pub conta: C,
    pub mapa: Arc<Mutex<Mapa>>,
    pub motor: Sender<Entrada>,
    pub avisos: Sender<Aviso>,
    pub notas: Sender<Nota>,
    pub fim: Sender<Fim>,
    pub agora: fn() -> Ns,
    /// nenhuma ordem sai: toda ordem volta recusada
    pub so_olhar: bool,
}

impl<C: Conta> Executor<C> {
    /// A thread que envia. Depois de `acabou`, nada: atras de uma chamada presa ha' saidas repetidas, e a subida nova nao saberia delas.
    pub fn rodar(mut self, rx: Receiver<Ordem>, acordada_por: Duration, acabou: &AtomicBool) {
        enviar(rx, acordada_por, |o| if !acabou.load(Relaxed) { self.fazer(o) });
    }

    fn diz(&self, ev: Evento) {
        let _ = self.motor.send(Entrada::Evento((self.agora)(), ev));
    }

    pub fn fazer(&mut self, o: Ordem) {
        let c = match o.o {
            Saida::Externo(Externo::Encerrar { codigo, motivo, conta }) => {
                let _ = self.fim.send(Fim { codigo, motivo, conta });
                return;
            }
            Saida::Externo(_) if self.so_olhar => {
                let _ = self.notas.send(Nota::Linha { t: (self.agora)(), ativo: None, ev: "SO_OLHAR",
                                                      obs: "pedido externo de ordem bloqueado".into() });
                return;
            }
            Saida::Externo(x) => {
                let _ = self.avisos.send(Aviso::Externo(x));
                return;
            }
            Saida::Comando(c) => c,
        };
        let (r, a, lado, qtd, tipo) = match c {
            Comando::Mercado { r, ativo, lado, qtd } => (r, ativo, lado, qtd, Tipo::Mercado),
            Comando::Limite { r, ativo, lado, qtd, preco } => (r, ativo, lado, qtd, Tipo::Limite(preco)),
            Comando::Stop { r, ativo, lado, qtd, disparo, limite } => (r, ativo, lado, qtd, Tipo::Stop { disparo, limite }),
            Comando::Cancelar { r } if self.so_olhar => return self.diz(Evento::Cancelamento(r, false)),
            Comando::Alterar { r, .. } if self.so_olhar => return self.diz(Evento::Alteracao(r, false)),
            Comando::Cancelar { r } => return self.cancelar(r),
            Comando::Alterar { r, qtd, preco, disparo } => return self.alterar(r, qtd, preco, disparo),
            Comando::Consultar { r } => {
                let _ = self.avisos.send(Aviso::Consultar(r));
                return;
            }
        };
        let antes = (self.agora)();
        let volta = if self.so_olhar {
            Err(Some(0))
        } else {
            trancar(&self.mapa).enviando = true;
            let v = self.conta.enviar(a, lado, qtd, tipo);
            let mut m = trancar(&self.mapa);
            if let Ok(id) = v {
                m.por(r, id);
            }
            m.enviando = false;
            v
        };
        let depois = (self.agora)();
        match volta {
            Ok(id) => drop(self.avisos.send(Aviso::Ordem(id))),
            Err(Some(_)) => self.diz(Evento::Ordem(r, Situacao { executada: 0, medio: 0.0, estado: EstadoOrdem::Recusada })),
            Err(None) => drop(self.avisos.send(Aviso::Perdida { r, ativo: a, lado, qtd })),
        }
        let _ = self.notas.send(Nota::Enviada(Enviada { t: depois, r, volta, nasceu: o.nasceu, antes }));
    }

    fn cancelar(&self, r: Ref) {
        let local = trancar(&self.mapa).registrar(r, Pedido::Cancelar);
        let ok = local.is_some_and(|l| self.conta.cancelar(l).is_ok());
        self.diz(Evento::Cancelamento(r, ok));
        if let Some(l) = local {
            let _ = self.avisos.send(Aviso::Ordem(l));
        }
    }

    fn alterar(&self, r: Ref, qtd: i64, preco: f64, disparo: f64) {
        let (pedido, local) = {
            let mut mapa = trancar(&self.mapa);
            let pedido = Pedido::Alterar { qtd, preco, disparo, desde: (self.agora)() };
            (pedido, mapa.registrar(r, pedido))
        };
        let ok = local.is_some_and(|l| self.conta.alterar(l, qtd, preco, disparo).is_ok());
        let _ = self.notas.send(Nota::Alterada { t: (self.agora)(), r, qtd, preco, disparo, ok });
        match local {
            Some(l) if ok => drop(self.avisos.send(Aviso::Ordem(l))),
            _ => {
                if let Some(l) = local {
                    trancar(&self.mapa).concluir_alteracao(l, r, pedido);
                }
                self.diz(Evento::Alteracao(r, false));
            }
        }
    }
}

// ------------------------------------------------------------------------------------------------ quem ouve
/// O que a corretora mostra da conta, para o painel.
#[derive(Clone, Default)]
pub struct DaConta {
    pub ativos: [Option<NaConta>; N_ATIVOS],
    /// as ordens vivas, e se sao do motor
    pub vivas: Vec<(Ficha, bool)>,
}

struct Perdida {
    r: Ref,
    ativo: Ativo,
    lado: Lado,
    qtd: i64,
    desde: Ns,
}

/// O operador quer aumentar uma ordem pelo id: quem decide confere os limites antes de a DLL saber.
struct Aumento {
    f: Ficha,
    r: Option<Ref>,
    qtd: i64,
    preco: f64,
    disparo: f64,
    volta: Receiver<Result<(), &'static str>>,
}

/// O ajuste `ordem_de_fora_aviso`, que quem ouve a corretora consulta.
pub static AVISA_DE_FORA: AtomicBool = AtomicBool::new(true);

pub struct Ordens<C: Conta> {
    conta: C,
    mapa: Arc<Mutex<Mapa>>,
    motor: Sender<Entrada>,
    notas: Sender<Nota>,
    quem: (String, i32),
    /// quando o motor subiu: a execucao de antes nao e' novidade
    inicio: Ms,
    agora: fn() -> Ns,
    /// o que ja' se contou das ordens de fora
    base: HashMap<i64, (i64, f64)>,
    estranhas: HashMap<i64, Ns>,
    rever: Vec<(Ns, i64)>,
    vivas: Vec<i64>,
    perdidas: Vec<Perdida>,
    aumentos: Vec<Aumento>,
    esquecidas: DeFora,
    prox_posicao: Ns,
    prox_ronda: Ns,
    prox_lista: Ns,
    pub vista: Arc<Mutex<DaConta>>,
}

impl<C: Conta> Ordens<C> {
    /// `ja` = as ordens que a corretora mostrava na subida.
    pub fn novas(conta: C, mapa: Arc<Mutex<Mapa>>, motor: Sender<Entrada>, notas: Sender<Nota>, quem: (String, i32), agora: fn() -> Ns,
                 ja: &[Ficha]) -> Ordens<C> {
        Ordens {
            conta, mapa, motor, notas, quem, inicio: agora() / MS, agora, base: ja.iter().map(|f| (f.local, (f.executada, f.medio))).collect(),
            estranhas: HashMap::new(), rever: vec![], vivas: vec![], perdidas: vec![], aumentos: vec![], esquecidas: DeFora::default(),
            prox_posicao: 0, prox_ronda: 0, prox_lista: 0, vista: Arc::default(),
        }
    }

    pub fn rodar(mut self, rx: Receiver<Aviso>, acordada_por: Duration) {
        let mut acordada = Instant::now();
        loop {
            let dorme = if self.rever.is_empty() && self.perdidas.is_empty() && self.aumentos.is_empty() { 100 } else { 2 };
            match proximo(&rx, acordada, Duration::from_millis(dorme)) {
                Ok(a) => {
                    self.aviso(a);
                    acordada = Instant::now() + acordada_por;
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            self.tempo();
        }
    }

    fn diz(&self, ev: Evento) {
        let _ = self.motor.send(Entrada::Evento((self.agora)(), ev));
    }
    fn linha(&self, ev: &'static str, ativo: Option<Ativo>, obs: String) {
        let _ = self.notas.send(Nota::Linha { t: (self.agora)(), ativo, ev, obs });
    }
    fn daqui_a(&mut self, ms: i64, local: i64) {
        if !self.rever.iter().any(|x| x.1 == local) {
            self.rever.push(((self.agora)() + ms * MS, local));
        }
    }

    pub fn aviso(&mut self, a: Aviso) {
        match a {
            Aviso::Ordem(local) => self.tratar(local),
            // a DLL tambem conta o que ela mesma pediu a outra corretora
            Aviso::Resposta(0, corretora, ..) if corretora != self.quem.1 => {}
            Aviso::Resposta(local, _, codigo, texto) => {
                if recusou(codigo) {
                    self.linha("RESPOSTA_RECUSA", None, format!("id={local} codigo {codigo}: {texto}"));
                    let quem = trancar(&self.mapa).recusa(local);
                    match quem {
                        Some((r, Pedido::Cancelar)) => self.diz(Evento::Cancelamento(r, false)),
                        Some((r, Pedido::Alterar { .. })) => self.diz(Evento::Alteracao(r, false)),
                        // a alteracao ja' valia como feita: o motor fica sabendo o que a bolsa tem
                        Some((r, Pedido::Envio)) => {
                            if let Some(f) = self.conta.ordem(local).filter(|f| f.preco > 0.0 && estado(f.estado) == Some(EstadoOrdem::Viva)) {
                                self.diz(Evento::NaBolsa(r, f.qtd, f.preco, f.disparo.max(0.0)));
                            }
                        }
                        None => {}
                    }
                }
                self.tratar(local);
            }
            Aviso::Posicao => self.prox_posicao = self.prox_posicao.min((self.agora)()),
            Aviso::Consultar(r) => {
                let local = trancar(&self.mapa).local(r);
                if let Some(l) = local {
                    self.tratar(l);
                }
            }
            Aviso::Perdida { r, ativo, lado, qtd } => {
                self.linha("ENVIO_COM_EXCECAO", Some(ativo), "a DLL levantou uma excecao no envio: procurando a ordem".into());
                self.perdidas.push(Perdida { r, ativo, lado, qtd, desde: (self.agora)() });
            }
            Aviso::Externo(x) => self.pedido_do_operador(x),
            Aviso::Conta(quem, ja) => {
                self.quem = quem;
                self.inicio = (self.agora)() / MS;
                self.base = ja.iter().map(|f| (f.local, (f.executada, f.medio))).collect();
                self.estranhas.clear();
                self.rever.clear();
                self.vivas.clear();
                self.perdidas.clear();
                self.aumentos.clear();
                self.esquecidas = DeFora::default();
                *trancar(&self.vista) = DaConta::default();
                (self.prox_posicao, self.prox_lista) = (0, 0);
            }
            Aviso::Contrato(_) => {}
        }
    }

    pub fn tempo(&mut self) {
        let t = (self.agora)();
        while let Some(i) = self.rever.iter().position(|x| x.0 <= t) {
            let local = self.rever.swap_remove(i).1;
            self.tratar(local);
        }
        if !self.perdidas.is_empty() {
            self.procurar_as_perdidas(t);
        }
        if !self.aumentos.is_empty() {
            self.aumentar();
        }
        if t >= self.prox_posicao {
            self.prox_posicao = t + S;
            for a in Ativo::TODOS {
                if let Some(p) = self.conta.posicao(a) {
                    self.diz(Evento::Posicao(a, p.posicao, p.medio));
                    trancar(&self.vista).ativos[a as usize] = Some(p);
                }
            }
        }
        // um aviso pode se perder: as vivas sao relidas de tempo em tempo
        if t >= self.prox_ronda {
            self.prox_ronda = t + if self.vivas.is_empty() { S } else { 250 * MS };
            for local in self.vivas.clone() {
                self.tratar(local);
            }
        }
        if t >= self.prox_lista {
            self.prox_lista = t + 5 * S;
            self.listar(t);
        }
    }

    fn tratar(&mut self, local: i64) {
        let quem = trancar(&self.mapa).nossa(local);
        let Some((r, pedido)) = quem else { return self.de_fora(local) };
        let Some(f) = self.conta.ordem(local) else { return self.daqui_a(20, local) };
        // O id mudou de dono durante a consulta. Nao atribua a execucao
        // a referencia antiga. Leia outra ficha para a associacao atual.
        if trancar(&self.mapa).local(r) != Some(local) {
            return self.daqui_a(0, local);
        }
        let Some(mut e) = estado(f.estado) else { return self.daqui_a(20, local) };
        if f.executada > 0 && f.medio <= 0.0 {
            return self.daqui_a(5, local); // o preco ainda nao chegou: sem ele a conta sairia errada
        }
        if e == EstadoOrdem::Executada && f.executada < f.qtd {
            e = EstadoOrdem::Viva; // "executada" sem todas as execucoes: o resto esta' chegando
            self.daqui_a(5, local);
        }
        self.diz(Evento::Ordem(r, Situacao { executada: f.executada, medio: f.medio, estado: e }));
        self.no_painel(&f, !e.final_());
        if e.final_() {
            self.vivas.retain(|x| *x != local);
            if e == EstadoOrdem::Recusada {
                self.linha("ORDEM_REJEITADA", f.ativo, format!("id={local} executada {} de {} | MOTIVO: {}", f.executada, f.qtd, f.texto));
            }
            return;
        }
        if !self.vivas.contains(&local) {
            self.vivas.push(local);
        }
        if let Pedido::Alterar { qtd, preco, disparo, desde } = pedido {
            let feita = f.qtd == qtd && f.preco == preco && (disparo == 0.0 || f.disparo == disparo);
            // o silencio nao vale para menos com a bolsa ainda mostrando mais: ela executaria a de antes
            if (feita || f.qtd <= qtd && (self.agora)() - desde >= ALTERADA)
                && trancar(&self.mapa).concluir_alteracao(local, r, pedido) {
                self.diz(Evento::Alteracao(r, true));
            }
        }
    }

    /// Esta ordem, como esta' agora, na lista do painel: ela so' se refaz inteira de 5 em 5 s.
    fn no_painel(&self, f: &Ficha, viva: bool) {
        let mut v = trancar(&self.vista);
        match v.vivas.iter().position(|x| x.0.local == f.local) {
            Some(k) if viva => {
                let nome = std::mem::take(&mut v.vivas[k].0.nome); // so' a lista inteira traz o nome na bolsa
                v.vivas[k].0 = Ficha { nome, ..f.clone() };
            }
            Some(k) => drop(v.vivas.remove(k)),
            None if viva => v.vivas.push((f.clone(), true)),
            None => {}
        }
    }

    /// Uma ordem que o motor nao mandou: do Desktop, do celular, ou de outra sessao.
    fn de_fora(&mut self, local: i64) {
        let t = (self.agora)();
        let desde = *self.estranhas.entry(local).or_insert(t);
        if trancar(&self.mapa).enviando || t - desde < DE_FORA {
            return self.daqui_a(20, local);
        }
        let Some(f) = self.conta.ordem(local) else { return };
        let Some(a) = f.ativo.filter(|_| f.conta == self.quem) else { return };
        let lado = Lado::de(f.lado);
        if let Some(i) = self.perdidas.iter().position(|p| p.ativo == a && p.lado == lado && p.qtd == f.qtd) {
            let p = self.perdidas.swap_remove(i);
            trancar(&self.mapa).por(p.r, local);
            return self.tratar(local);
        }
        let antiga = f.mudou.para_ms() < self.inicio - 2000;
        let (ja, medio) = self.base.get(&local).copied().unwrap_or(if antiga { (f.executada, f.medio) } else { (0, 0.0) });
        let dq = f.executada - ja;
        if dq > 0 && f.medio <= 0.0 {
            return self.daqui_a(20, local);
        }
        self.base.insert(local, (f.executada, f.medio));
        if dq > 0 {
            let preco = (f.medio * f.executada as f64 - medio * ja as f64) / dq as f64;
            self.linha("EXECUCAO_DE_FORA", Some(a), format!("id={local} {} {dq} a {preco}: nao e' do motor (Desktop ou celular)",
                                                          if f.lado > 0 { "COMPRA" } else { "VENDA" }));
            self.diz(Evento::Fora(a, lado, dq, preco));
            self.prox_posicao = t;
        }
    }

    fn procurar_as_perdidas(&mut self, t: Ns) {
        for f in self.conta.ordens() {
            let nova = !self.base.contains_key(&f.local) && f.mudou.para_ms() >= self.inicio;
            if nova && trancar(&self.mapa).nossa(f.local).is_none() {
                self.estranhas.insert(f.local, t - DE_FORA);
                self.de_fora(f.local);
            }
        }
        let recusada = Situacao { executada: 0, medio: 0.0, estado: EstadoOrdem::Recusada };
        for i in (0..self.perdidas.len()).rev().filter(|i| t - self.perdidas[*i].desde >= PERDIDA).collect::<Vec<_>>() {
            let p = self.perdidas.swap_remove(i);
            self.linha("ENVIO_COM_EXCECAO", Some(p.ativo), "nenhuma ordem apareceu em 3 s: vale como recusada".into());
            self.diz(Evento::Ordem(p.r, recusada));
        }
    }

    /// As ordens vivas da conta, para o painel e para achar a esquecida em outra tela.
    fn listar(&mut self, t: Ns) {
        // Descartar o historico e alocar a lista antes de disputar o mapa com o envio.
        let mut vivas: Vec<_> = self.conta.ordens().into_iter()
            .filter(|f| f.ativo.is_some() && estado(f.estado) == Some(EstadoOrdem::Viva))
            .map(|f| (f, false)).collect();
        if !vivas.is_empty() {
            let m = trancar(&self.mapa);
            for (f, nossa) in &mut vivas {
                *nossa = m.nossa(f.local).is_some();
            }
        }
        let de_fora: Vec<(String, Ativo)> = vivas.iter().filter(|x| !x.1).filter_map(|x| x.0.ativo.map(|a| (x.0.local.to_string(), a))).collect();
        let posicoes = {
            let mut v = trancar(&self.vista);
            v.vivas = vivas;
            v.ativos.map(|x| x.map_or(0, |p| p.posicao))
        };
        for (id, a) in self.esquecidas.conferir(t, &de_fora, |a| posicoes[a as usize] != 0) {
            if AVISA_DE_FORA.load(Relaxed) {
                self.linha("ORDEM_DE_FORA_SEM_POSICAO", Some(a), format!("id={id} viva ha' 20 s sem posicao no ativo: nao e' do motor, e ele nunca a cancela"));
            }
        }
    }

    /// Pergunta a quem decide, sem esperar aqui: a resposta se le' em `tempo`.
    fn pedir_aumento(&mut self, f: Ficha, qtd: i64, preco: f64, disparo: f64) -> Result<(), &'static str> {
        let a = f.ativo.ok_or("nao sei de que ativo ela e'")?;
        if self.aumentos.iter().any(|x| x.f.local == f.local) {
            return Err("ja' ha' um aumento desta ordem em curso");
        }
        let r = trancar(&self.mapa).nossa(f.local).map(|x| x.0);
        let (lado, de, para) = (Lado::de(f.lado), f.qtd - f.executada, qtd - f.executada);
        let (manda, volta) = channel();
        let _ = self.motor.send(Entrada::Fazer(Box::new(move |n, _, t, _, _| {
            let _ = manda.send(n.aumentar(t, r, a, lado, de, para));
        })));
        self.aumentos.push(Aumento { f, r, qtd, preco, disparo, volta });
        Ok(())
    }

    /// Os aumentos que quem decide ja' respondeu.
    fn aumentar(&mut self) {
        for i in (0..self.aumentos.len()).rev() {
            let pode = match self.aumentos[i].volta.try_recv() {
                Ok(r) => r,
                Err(TryRecvError::Empty) => continue,
                Err(TryRecvError::Disconnected) => Err("quem decide nao respondeu"),
            };
            let x = self.aumentos.swap_remove(i);
            let obs = match pode {
                Err(porque) => format!("recusada: {porque}"),
                Ok(()) => match self.conta.alterar(x.f.local, x.qtd, x.preco, x.disparo) {
                    Ok(()) => "pedido enviado".into(),
                    Err(e) => {
                        if let Some(r) = x.r {
                            self.diz(Evento::NaBolsa(r, x.f.qtd, x.f.preco, x.f.disparo.max(0.0))); // o aumento deixa de contar
                        }
                        e
                    }
                },
            };
            self.linha("ALTERAR_ORDEM", x.f.ativo, format!("id={}: {obs}", x.f.local));
        }
    }

    fn pedido_do_operador(&mut self, x: Externo) {
        match x {
            Externo::CancelarId(id) => {
                let r = match id.parse::<i64>() {
                    Ok(local) => self.conta.cancelar(local),
                    Err(_) => match self.conta.ordens().iter().find(|f| f.nome == id) {
                        Some(f) => self.conta.cancelar(f.local),
                        None => Err("ordem nao encontrada".into()),
                    },
                };
                self.linha("CANCELAR_ORDEM", None, format!("id={id}: {}", r.err().unwrap_or("pedido enviado".into())));
            }
            Externo::CancelarAtivo(a) => {
                let v: Vec<i64> = self.conta.ordens().iter().filter(|f| f.ativo == Some(a) && estado(f.estado) == Some(EstadoOrdem::Viva))
                    .map(|f| f.local).collect();
                let ok = v.iter().filter(|l| self.conta.cancelar(**l).is_ok()).count();
                self.linha("CANCELAR_ORDEM", Some(a), format!("{ok} de {} pedidos enviados", v.len()));
            }
            Externo::AlterarId { id, preco, stop, qtd } => {
                let Some(f) = id.parse::<i64>().ok().and_then(|l| self.conta.ordem(l)) else {
                    return self.linha("ALTERAR_ORDEM", None, format!("id={id}: ordem nao encontrada"));
                };
                let (nova, preco, disparo) = (qtd.unwrap_or(f.qtd), preco.unwrap_or(f.preco), stop.unwrap_or(f.disparo).max(0.0));
                let porque = if qtd.is_some() && nova <= f.executada {
                    format!("recusada: {nova} com {} ja' executada(s) (para tirar a ordem, cancelar_ordem)", f.executada)
                } else if nova > f.qtd {
                    match self.pedir_aumento(f, nova, preco, disparo) {
                        Ok(()) => return,
                        Err(e) => format!("recusada: {e}"),
                    }
                } else {
                    self.conta.alterar(f.local, nova, preco, disparo).err().unwrap_or("pedido enviado".into())
                };
                self.linha("ALTERAR_ORDEM", None, format!("id={id}: {porque}"));
            }
            Externo::Encerrar { .. } => {} // o Executor ja' o mandou a quem cuida do processo
        }
    }
}

#[cfg(test)]
mod testes {
    use super::*;
    use crate::dll::Data;
    use crate::ajustes::Ajustes;
    use crate::comandos::Comandos;
    use crate::nucleo::{Nucleo, OrdemManual};
    use std::cell::Cell;
    use std::sync::mpsc::channel;

    thread_local!(static T: Cell<Ns> = const { Cell::new(0) });
    const INICIO: Ms = 1_797_344_430_125; // 15/12/2026 11:20:30
    fn agora() -> Ns {
        INICIO * MS + T.get()
    }
    fn passam(ms: i64) {
        T.set(T.get() + ms * MS);
    }

    #[derive(Default)]
    struct La {
        ordens: Vec<Ficha>,
        volta: Option<Result<i64, Option<i64>>>,
        nega: bool,
        pedidos: Vec<String>,
        durante_leitura: Option<Box<dyn FnOnce() + Send>>,
        durante_pedido: Option<Box<dyn FnOnce() + Send>>,
    }
    #[derive(Clone, Default)]
    struct Mentira(Arc<Mutex<La>>);
    impl Conta for Mentira {
        fn enviar(&self, a: Ativo, lado: Lado, qtd: i64, tipo: Tipo) -> Result<i64, Option<i64>> {
            let mut l = trancar(&self.0);
            let v = l.volta.unwrap_or(Ok(100 + l.ordens.len() as i64));
            if let Ok(id) = v {
                let preco = if let Tipo::Limite(p) = tipo { p } else { -1.0 };
                l.ordens.push(ficha(id, a, lado as i64, qtd, preco));
            }
            v
        }
        fn cancelar(&self, local: i64) -> Result<(), String> {
            let mut l = trancar(&self.0);
            if let Some(f) = l.durante_pedido.take() {
                f();
            }
            l.pedidos.push(format!("cancelar {local}"));
            if l.nega { Err("nao".into()) } else { Ok(()) }
        }
        fn alterar(&self, local: i64, qtd: i64, preco: f64, _: f64) -> Result<(), String> {
            let mut l = trancar(&self.0);
            if let Some(f) = l.durante_pedido.take() {
                f();
            }
            l.pedidos.push(format!("alterar {local} {qtd} {preco}"));
            if l.nega { Err("nao".into()) } else { Ok(()) }
        }
        fn ordem(&self, local: i64) -> Option<Ficha> {
            let mut l = trancar(&self.0);
            let ficha = l.ordens.iter().find(|f| f.local == local).cloned();
            let acao = l.durante_leitura.take();
            drop(l);
            if let Some(f) = acao {
                f();
            }
            ficha
        }
        fn ordens(&self) -> Vec<Ficha> {
            trancar(&self.0).ordens.clone()
        }
        fn posicao(&self, _: Ativo) -> Option<NaConta> {
            None
        }
    }
    fn ficha(local: i64, a: Ativo, lado: i64, qtd: i64, preco: f64) -> Ficha {
        Ficha { local, nome: format!("B{local}"), conta: ("1".into(), 2), ativo: Some(a), ticker: "T".into(), lado, tipo: 2, qtd, executada: 0,
                medio: 0.0, preco, disparo: 0.0, estado: 0, mudou: Data::de(agora() / MS), texto: String::new() }
    }

    struct Bancada {
        la: Mentira,
        e: Executor<Mentira>,
        o: Ordens<Mentira>,
        rx: Receiver<Entrada>,
        avisos: Receiver<Aviso>,
        notas: Receiver<Nota>,
    }
    impl Bancada {
        fn nova(ja: &[Ficha]) -> Bancada {
            T.set(0);
            let (la, mapa) = (Mentira::default(), Arc::<Mutex<Mapa>>::default());
            let ((motor, rx), (avisos, rx_avisos), (notas, rx_notas), (fim, _)) = (channel(), channel(), channel(), channel());
            let e = Executor { conta: la.clone(), mapa: mapa.clone(), motor: motor.clone(), avisos, notas: notas.clone(), fim, agora, so_olhar: false };
            trancar(&la.0).ordens.extend(ja.iter().cloned());
            let o = Ordens::novas(la.clone(), mapa, motor, notas, ("1".into(), 2), agora, ja);
            Bancada { la, e, o, rx, avisos: rx_avisos, notas: rx_notas }
        }
        fn manda(&mut self, c: Comando) {
            self.e.fazer(Ordem { nasceu: agora(), o: Saida::Comando(c) });
        }
        /// Trata tudo o que esta' na fila e devolve o que o motor ficou sabendo.
        fn roda(&mut self) -> Vec<Evento> {
            while let Ok(a) = self.avisos.try_recv() {
                self.o.aviso(a);
            }
            self.o.tempo();
            self.rx.try_iter().filter_map(|e| if let Entrada::Evento(_, e) = e { Some(e) } else { None }).collect()
        }
        fn muda(&self, local: i64, f: impl FnOnce(&mut Ficha)) {
            f(trancar(&self.la.0).ordens.iter_mut().find(|f| f.local == local).unwrap());
        }
    }
    fn compra(r: Ref) -> Comando {
        Comando::Mercado { r, ativo: Ativo::Win, lado: Lado::Compra, qtd: 2 }
    }
    fn viu(v: &[Evento]) -> String {
        format!("{v:?}")
    }

    #[test]
    fn a_ordem_vai_e_a_execucao_volta_com_o_preco() {
        let mut b = Bancada::nova(&[]);
        b.manda(compra(7));
        assert!(viu(&b.roda()).contains("Ordem(7, Situacao { executada: 0, medio: 0.0, estado: Viva })"));
        // executou, mas o preco ainda nao chegou: o motor nao pode saber ainda
        b.muda(100, |f| (f.executada, f.estado) = (2, 2));
        b.o.aviso(Aviso::Ordem(100));
        assert!(b.roda().is_empty());
        b.muda(100, |f| f.medio = 170_000.0);
        passam(6);
        assert_eq!(viu(&b.roda()), "[Ordem(7, Situacao { executada: 2, medio: 170000.0, estado: Executada })]");
        // "executada" com contrato faltando ainda e' viva
        b.manda(compra(8));
        b.muda(101, |f| (f.executada, f.medio, f.estado) = (1, 170_005.0, 2));
        b.o.aviso(Aviso::Ordem(101));
        assert!(viu(&b.roda()).contains("Ordem(8, Situacao { executada: 1, medio: 170005.0, estado: Viva })"));
    }

    #[test]
    fn o_envio_que_nao_deu() {
        let mut b = Bancada::nova(&[]);
        trancar(&b.la.0).volta = Some(Err(Some(-5)));
        b.manda(compra(1));
        assert_eq!(viu(&b.roda()), "[Ordem(1, Situacao { executada: 0, medio: 0.0, estado: Recusada })]");
        // a excecao: pode ter saido. Aqui saiu, e e' achada pela lista
        trancar(&b.la.0).volta = Some(Err(None));
        b.manda(compra(2));
        assert!(b.roda().is_empty());
        trancar(&b.la.0).ordens.push(ficha(500, Ativo::Win, 1, 2, 0.0));
        b.muda(500, |f| (f.executada, f.medio, f.estado) = (2, 9.0, 2));
        passam(5);
        assert_eq!(viu(&b.roda()), "[Ordem(2, Situacao { executada: 2, medio: 9.0, estado: Executada })]");
        // e aqui nao saiu nada
        b.manda(compra(3));
        assert!(b.roda().is_empty());
        passam(2900);
        assert!(b.roda().is_empty());
        passam(200);
        assert_eq!(viu(&b.roda()), "[Ordem(3, Situacao { executada: 0, medio: 0.0, estado: Recusada })]");
    }

    #[test]
    fn a_alteracao_vale_pela_ficha_ou_pelo_silencio_e_a_recusa_desfaz() {
        let mut b = Bancada::nova(&[]);
        b.manda(Comando::Limite { r: 1, ativo: Ativo::Win, lado: Lado::Venda, qtd: 1, preco: 170_500.0 });
        b.roda();
        let altera = Comando::Alterar { r: 1, qtd: 1, preco: 170_400.0, disparo: 0.0 };
        b.manda(altera);
        assert!(!viu(&b.roda()).contains("Alteracao"), "ainda nao se sabe");
        b.muda(100, |f| f.preco = 170_400.0);
        b.o.aviso(Aviso::Ordem(100));
        assert!(viu(&b.roda()).contains("Alteracao(1, true)"));
        // a ficha nao mostra e ninguem recusa: depois de meio segundo vale
        b.manda(Comando::Alterar { r: 1, qtd: 1, preco: 170_300.0, disparo: 0.0 });
        b.roda();
        passam(300);
        assert!(!viu(&b.roda()).contains("Alteracao"));
        passam(300);
        assert!(viu(&b.roda()).contains("Alteracao(1, true)"));
        // recusada pela corretora
        b.manda(Comando::Alterar { r: 1, qtd: 1, preco: 170_200.0, disparo: 0.0 });
        b.roda();
        b.o.aviso(Aviso::Resposta(100, 2, 5, "fora do tunel".into()));
        assert!(viu(&b.roda()).contains("Alteracao(1, false)"));
        passam(2000);
        assert!(!viu(&b.roda()).contains("Alteracao"), "uma resposta so'");
        // o pedido da propria DLL a outra corretora nao interessa; o da nossa aparece
        b.o.aviso(Aviso::Resposta(0, 53, 3, "nao esta' logado".into()));
        b.o.aviso(Aviso::Resposta(0, 2, 3, "da nossa".into()));
        let v: Vec<String> = b.notas.try_iter().filter_map(|n| if let Nota::Linha { obs, .. } = n { Some(obs) } else { None }).collect();
        assert!(!v.iter().any(|l| l.contains("logado")) && v.iter().any(|l| l.contains("da nossa")), "{v:?}");
        // recusada na hora
        trancar(&b.la.0).nega = true;
        b.manda(altera);
        b.manda(Comando::Cancelar { r: 1 });
        assert!(viu(&b.roda()).contains("Alteracao(1, false), Cancelamento(1, false)"));
        assert!(trancar(&b.la.0).pedidos.last().unwrap() == "cancelar 100");
    }

    #[test]
    fn a_reducao_nao_vale_pelo_silencio() {
        let mut b = Bancada::nova(&[]);
        b.manda(Comando::Stop { r: 1, ativo: Ativo::Win, lado: Lado::Venda, qtd: 3, disparo: 166_300.0, limite: 166_200.0 });
        b.muda(100, |f| (f.preco, f.disparo) = (166_200.0, 166_300.0));
        b.roda();
        b.manda(Comando::Alterar { r: 1, qtd: 1, preco: 166_200.0, disparo: 166_300.0 });
        for _ in 0..8 {
            passam(250);
            assert!(!viu(&b.roda()).contains("Alteracao"), "a bolsa ainda mostra 3: o motor nao pode contar com 1");
        }
        b.muda(100, |f| f.qtd = 1);
        b.o.aviso(Aviso::Ordem(100));
        assert!(viu(&b.roda()).contains("Alteracao(1, true)"));
        // o aumento e o preco seguem valendo pelo silencio
        b.manda(Comando::Alterar { r: 1, qtd: 2, preco: 166_250.0, disparo: 166_350.0 });
        b.roda();
        passam(600);
        assert!(viu(&b.roda()).contains("Alteracao(1, true)"));
    }

    /// Quem decide, do outro lado da fila: um WIN negociando agora, com teto de 2 contratos.
    fn quem_decide() -> (Nucleo, Comandos) {
        let mut n = Nucleo::novo(Ajustes::default());
        let c = Comandos::novo(&mut n, "", true).0;
        n.aj.teto_contratos[0] = 2;
        n.evento(agora(), &Evento::Negocio(Ativo::Win, Negocio { ms: agora() / MS, preco: 170_000.0, qtd: 1, tipo: 2, ..Default::default() }),
                 &mut vec![], &mut vec![]);
        (n, c)
    }
    /// O operador muda a ordem pelo id; quem decide responde. Devolve o que se disse no registro.
    fn altera(b: &mut Bancada, d: &mut (Nucleo, Comandos), id: i64, qtd: Option<i64>, preco: Option<f64>) -> String {
        b.e.fazer(Ordem { nasceu: agora(), o: Saida::Externo(Externo::AlterarId { id: id.to_string(), preco, stop: None, qtd }) });
        for _ in 0..3 {
            while let Ok(a) = b.avisos.try_recv() {
                b.o.aviso(a);
            }
            for e in b.rx.try_iter().collect::<Vec<_>>() {
                match e {
                    Entrada::Fazer(f) => f(&mut d.0, &mut d.1, agora(), &mut vec![], &mut vec![]),
                    Entrada::Evento(t, e) => d.0.evento(t, &e, &mut vec![], &mut vec![]),
                    _ => {}
                }
            }
            b.o.tempo();
        }
        let linhas = b.notas.try_iter().filter_map(|n| if let Nota::Linha { ev: "ALTERAR_ORDEM", obs, .. } = n { Some(obs) } else { None });
        linhas.collect::<Vec<_>>().join(" / ")
    }
    fn pedidos(b: &Bancada) -> Vec<String> {
        std::mem::take(&mut trancar(&b.la.0).pedidos)
    }
    /// Uma compra a limite de 1 WIN do operador, viva na corretora como a ordem 100.
    fn com_limite() -> (Bancada, (Nucleo, Comandos)) {
        let (mut b, mut d) = (Bancada::nova(&[]), quem_decide());
        let mut out = vec![];
        d.0.pedir(agora(), Ativo::Win, OrdemManual::nova(Lado::Compra, 1, 169_900.0, agora()), &mut out, &mut vec![]);
        b.manda(out[0]);
        b.roda();
        assert_eq!(d.0.mesas[0].exposicao(), 1);
        (b, d)
    }

    #[test]
    fn aumentar_uma_ordem_pelo_id_passa_pelos_limites() {
        let (mut b, mut d) = com_limite();
        let l = altera(&mut b, &mut d, 100, Some(20), None);
        assert!(l.contains("recusada") && l.contains("teto") && pedidos(&b).is_empty(), "nada vai a' DLL: {l}");
        assert_eq!(d.0.mesas[0].exposicao(), 1);
        assert!(altera(&mut b, &mut d, 100, Some(2), None).contains("pedido enviado"));
        assert_eq!((pedidos(&b), d.0.mesas[0].exposicao()), (vec!["alterar 100 2 169900".to_string()], 2), "e o aumento ja' conta");
        // com a conta travada nada aumenta; diminuir e mudar o preco passam sempre
        b.muda(100, |f| f.qtd = 2);
        d.0.aj.teto_contratos[0] = 100;
        d.0.trava = Some(Motivo::PerdaDoDia);
        let l = altera(&mut b, &mut d, 100, Some(3), None);
        assert!(l.contains("travada") && pedidos(&b).is_empty(), "{l}");
        altera(&mut b, &mut d, 100, Some(1), None);
        altera(&mut b, &mut d, 100, None, Some(169_800.0));
        assert_eq!(pedidos(&b), ["alterar 100 1 169900", "alterar 100 2 169800"]);
    }

    #[test]
    fn o_aumento_que_a_corretora_recusa_deixa_de_contar() {
        // na hora
        let (mut b, mut d) = com_limite();
        trancar(&b.la.0).nega = true;
        assert!(altera(&mut b, &mut d, 100, Some(2), None).contains("nao"));
        assert_eq!((pedidos(&b).len(), d.0.mesas[0].exposicao()), (1, 1));
        // e tarde, pelo aviso
        let (mut b, mut d) = com_limite();
        altera(&mut b, &mut d, 100, Some(2), None);
        assert_eq!(d.0.mesas[0].exposicao(), 2);
        b.o.aviso(Aviso::Resposta(100, 2, 5, "sem margem".into()));
        for e in b.roda() {
            d.0.evento(agora(), &e, &mut vec![], &mut vec![]);
        }
        assert_eq!(d.0.mesas[0].exposicao(), 1);
    }

    #[test]
    fn uma_ordem_que_fecha_cresce_ate_o_tamanho_da_posicao() {
        // comprado de 3 e uma venda a limite de 1, do Desktop; a conta esta' travada: so' o que fecha passa
        let (mut b, mut d) = (Bancada::nova(&[ficha(70, Ativo::Win, -1, 1, 170_500.0)]), quem_decide());
        (d.0.mesas[0].posicao, d.0.mesas[0].medio, d.0.mesas[0].dono) = (3, 170_000.0, Some(Dono::Manual));
        d.0.trava = Some(Motivo::PerdaDoDia);
        let l = altera(&mut b, &mut d, 70, Some(4), None);
        assert!(l.contains("travada") && pedidos(&b).is_empty(), "o 4o contrato abriria uma venda: {l}");
        altera(&mut b, &mut d, 70, Some(3), None);
        assert_eq!(pedidos(&b), ["alterar 70 3 170500"]);
    }

    #[test]
    fn a_quantidade_que_nao_faz_sentido_nem_sai() {
        let mut f = ficha(70, Ativo::Win, 1, 5, 169_900.0);
        (f.executada, f.medio) = (2, 169_900.0);
        let (mut b, mut d) = (Bancada::nova(&[f]), quem_decide());
        for q in [2, 1, 0, -3] {
            let l = altera(&mut b, &mut d, 70, Some(q), None);
            assert!(l.contains("recusada") && pedidos(&b).is_empty(), "{q}: {l}");
        }
        altera(&mut b, &mut d, 70, Some(3), None);
        assert_eq!(pedidos(&b), ["alterar 70 3 169900"]);
        // quem decide acabou: sem resposta, nada aumenta
        b.o.aviso(Aviso::Externo(Externo::AlterarId { id: "70".into(), preco: None, stop: None, qtd: Some(6) }));
        drop(b.rx.try_iter().collect::<Vec<_>>());
        b.o.tempo();
        assert!(pedidos(&b).is_empty());
    }

    #[test]
    fn a_recusa_que_chega_tarde_conta_ao_motor_o_que_a_bolsa_tem() {
        let mut b = Bancada::nova(&[]);
        b.manda(Comando::Stop { r: 1, ativo: Ativo::Win, lado: Lado::Venda, qtd: 1, disparo: 166_300.0, limite: 166_200.0 });
        b.muda(100, |f| (f.preco, f.disparo) = (166_200.0, 166_300.0));
        b.roda();
        b.manda(Comando::Alterar { r: 1, qtd: 1, preco: 166_400.0, disparo: 166_500.0 });
        b.roda();
        passam(600);
        assert!(viu(&b.roda()).contains("Alteracao(1, true)"), "meio segundo sem recusa: vale como feita");
        passam(100);
        b.o.aviso(Aviso::Resposta(100, 2, 5, "fora do tunel".into()));
        let v = viu(&b.roda());
        assert!(v.contains("NaBolsa(1, 1, 166200.0, 166300.0)"), "o stop na bolsa e' o de antes, e o motor acredita no novo: {v}");
        // a que ja' acabou nao tem mais o que corrigir
        b.muda(100, |f| f.estado = 4);
        b.o.aviso(Aviso::Resposta(100, 2, 5, "ordem cancelada".into()));
        assert!(!viu(&b.roda()).contains("NaBolsa"));
    }

    #[test]
    fn o_que_nao_e_do_motor() {
        T.set(0);
        let mut velha = ficha(50, Ativo::Win, 1, 3, 0.0);
        (velha.executada, velha.medio) = (1, 100.0);
        let mut b = Bancada::nova(&[velha]);
        b.roda();
        // a ordem que ja' existia na subida so' conta o que executar daqui em diante
        b.muda(50, |f| (f.executada, f.medio, f.estado) = (3, 120.0, 2));
        b.o.aviso(Aviso::Ordem(50));
        assert!(b.roda().is_empty(), "espera: pode ser a que o motor esta' mandando");
        passam(330);
        assert_eq!(viu(&b.roda()), "[Fora(Win, Compra, 2, 130.0)]");
        passam(1000);
        b.o.aviso(Aviso::Ordem(50));
        assert!(b.roda().is_empty(), "cada execucao uma vez");
        // uma execucao de outro dia que chega no historico nao e' novidade
        let mut antiga = ficha(60, Ativo::Wdo, -1, 1, 0.0);
        (antiga.executada, antiga.medio, antiga.mudou) = (1, 5000.0, Data::de(INICIO - 3_600_000));
        let mut outra_conta = ficha(61, Ativo::Wdo, -1, 1, 0.0);
        (outra_conta.executada, outra_conta.medio, outra_conta.conta.1) = (1, 5000.0, 53);
        trancar(&b.la.0).ordens.extend([antiga, outra_conta]);
        b.o.aviso(Aviso::Ordem(60));
        b.o.aviso(Aviso::Ordem(61));
        passam(400);
        assert!(b.roda().is_empty());
        passam(400);
        assert!(b.roda().is_empty());
    }

    #[test]
    fn o_aviso_que_chega_antes_de_o_envio_voltar_nao_e_de_fora() {
        let mut b = Bancada::nova(&[]);
        trancar(&b.o.mapa).enviando = true;
        trancar(&b.la.0).ordens.push(ficha(100, Ativo::Win, 1, 2, 0.0));
        b.muda(100, |f| (f.executada, f.medio, f.estado) = (2, 9.0, 2));
        b.o.aviso(Aviso::Ordem(100));
        passam(5000);
        assert!(b.roda().is_empty(), "um envio ainda nao voltou");
        trancar(&b.o.mapa).por(9, 100);
        trancar(&b.o.mapa).enviando = false;
        passam(25);
        assert_eq!(viu(&b.roda()), "[Ordem(9, Situacao { executada: 2, medio: 9.0, estado: Executada })]");
    }

    #[test]
    fn a_ordem_esquecida_em_outra_tela_so_avisa_e_o_ajuste_cala() {
        for liga in [true, false] {
            AVISA_DE_FORA.store(liga, Relaxed);
            let mut b = Bancada::nova(&[ficha(77, Ativo::Win, -1, 1, 160_000.0)]);
            for _ in 0..30 {
                passam(1000);
                b.roda();
            }
            let v = b.notas.try_iter().filter(|n| matches!(n, Nota::Linha { ev: "ORDEM_DE_FORA_SEM_POSICAO", .. })).count();
            assert_eq!(v, usize::from(liga), "uma vez por ordem, e so' com o ajuste ligado");
            assert!(trancar(&b.la.0).pedidos.is_empty(), "o motor nunca mexe nela");
        }
        AVISA_DE_FORA.store(true, Relaxed);
    }

    #[test]
    fn revisao_so_olhar_tambem_preserva_ordens_ja_vivas() {
        for observa in [false, true] {
            let mut b = Bancada::nova(&[ficha(88, Ativo::Win, 1, 1, 165_000.0)]);
            b.e.so_olhar = observa;
            trancar(&b.e.mapa).por(7, 88);
            b.manda(Comando::Cancelar { r: 7 });
            b.manda(Comando::Alterar { r: 7, qtd: 1, preco: 164_000.0, disparo: 0.0 });
            for x in [Externo::CancelarId("88".into()), Externo::CancelarAtivo(Ativo::Win),
                      Externo::AlterarId { id: "88".into(), qtd: Some(1), preco: Some(163_900.0), stop: None },
                      Externo::AlterarId { id: "88".into(), qtd: Some(2), preco: None, stop: None }] {
                b.e.fazer(Ordem { nasceu: agora(), o: Saida::Externo(x) });
            }
            while let Ok(a) = b.avisos.try_recv() { b.o.aviso(a); }
            assert_eq!(trancar(&b.la.0).pedidos.len(), if observa { 0 } else { 5 }, "o aumento nunca vai direto: {:?}", trancar(&b.la.0).pedidos);
            assert_eq!(b.rx.try_iter().filter(|e| matches!(e, Entrada::Fazer(_))).count(), !observa as usize, "quem decide so' ouve do aumento quando opera");
        }
    }

    #[test]
    fn latencia_consulta_atrasada_preserva_pedido_mais_novo() {
        for novo in [Pedido::Cancelar, Pedido::Alterar { qtd: 1, preco: 164_100.0, disparo: 0.0, desde: agora() + MS }] {
            let mut b = Bancada::nova(&[ficha(100, Ativo::Win, 1, 1, 164_000.0)]);
            let mapa = b.o.mapa.clone();
            trancar(&mapa).por(7, 100);
            trancar(&mapa).pediu(100, Pedido::Alterar { qtd: 1, preco: 164_000.0, disparo: 0.0, desde: agora() });
            // O envio registra outro pedido enquanto a consulta da ficha aguarda a DLL.
            trancar(&b.la.0).durante_leitura = Some(Box::new(move || mapa.try_lock().unwrap().pediu(100, novo)));
            b.o.tratar(100);
            assert_eq!(trancar(&b.o.mapa).nossa(100), Some((7, novo)));
            let ev: Vec<_> = b.rx.try_iter().collect();
            assert!(ev.iter().any(|e| matches!(e, Entrada::Evento(_, Evento::Ordem(7, _)))));
            assert!(!ev.iter().any(|e| matches!(e, Entrada::Evento(_, Evento::Alteracao(7, _)))));
        }
    }

    #[test]
    fn latencia_pedido_registrado_sem_trava_durante_a_dll() {
        let mut b = Bancada::nova(&[ficha(100, Ativo::Win, 1, 1, 164_000.0)]);
        trancar(&b.e.mapa).por(7, 100);
        let alterar = Pedido::Alterar { qtd: 2, preco: 164_100.0, disparo: 0.0, desde: agora() };
        for (c, pedido) in [
            (Comando::Alterar { r: 7, qtd: 2, preco: 164_100.0, disparo: 0.0 }, alterar),
            (Comando::Cancelar { r: 7 }, Pedido::Cancelar),
        ] {
            let mapa = b.e.mapa.clone();
            trancar(&b.la.0).durante_pedido = Some(Box::new(move || {
                assert_eq!(mapa.try_lock().unwrap().nossa(100), Some((7, pedido)));
            }));
            b.manda(c);
            assert!(trancar(&b.la.0).durante_pedido.is_none());
        }
    }

    #[test]
    fn latencia_troca_durante_a_consulta_exige_nova_ficha() {
        let mut b = Bancada::nova(&[ficha(100, Ativo::Win, 1, 1, 164_000.0)]);
        trancar(&b.e.mapa).por(7, 100);
        let mapa = b.o.mapa.clone();
        trancar(&b.la.0).durante_leitura = Some(Box::new(move || mapa.try_lock().unwrap().por(8, 100)));
        b.o.tratar(100);
        assert!(b.rx.try_recv().is_err());
        b.muda(100, |f| (f.executada, f.medio, f.estado) = (1, 164_000.0, 2));
        passam(1);
        let eventos = viu(&b.roda());
        assert!(eventos.contains("Ordem(8, Situacao { executada: 1"), "{eventos}");
        assert!(!eventos.contains("Ordem(7,"));
    }

    #[test]
    fn latencia_id_reatribuido_nao_cancela_a_ordem_errada() {
        let mut b = Bancada::nova(&[ficha(100, Ativo::Win, 1, 1, 164_000.0)]);
        trancar(&b.e.mapa).por(7, 100);
        trancar(&b.e.mapa).por(8, 100);
        b.manda(Comando::Cancelar { r: 7 });
        b.manda(Comando::Alterar { r: 7, qtd: 1, preco: 162_000.0, disparo: 0.0 });
        assert!(trancar(&b.la.0).pedidos.is_empty());
        assert_eq!(trancar(&b.e.mapa).nossa(100), Some((8, Pedido::Envio)));
        assert!(viu(&b.roda()).contains("Cancelamento(7, false), Alteracao(7, false)"));
    }

    #[test]
    fn so_olhar_nao_manda_nada() {
        let mut b = Bancada::nova(&[]);
        b.e.so_olhar = true;
        b.manda(compra(1));
        assert_eq!(viu(&b.roda()), "[Ordem(1, Situacao { executada: 0, medio: 0.0, estado: Recusada })]");
        assert!(trancar(&b.la.0).ordens.is_empty());
    }

    /// Uma conta que so' chama `F`, com o nome da chamada, de dentro dela.
    struct Porta<F: Fn(&'static str) + Send>(F);
    impl<F: Fn(&'static str) + Send> Conta for Porta<F> {
        fn enviar(&self, _: Ativo, _: Lado, _: i64, _: Tipo) -> Result<i64, Option<i64>> {
            (self.0)("enviar");
            Ok(1)
        }
        fn cancelar(&self, _: i64) -> Result<(), String> {
            (self.0)("cancelar");
            Ok(())
        }
        fn alterar(&self, _: i64, _: i64, _: f64, _: f64) -> Result<(), String> {
            (self.0)("alterar");
            Ok(())
        }
        fn ordem(&self, _: i64) -> Option<Ficha> {
            (self.0)("ordem");
            None
        }
        fn ordens(&self) -> Vec<Ficha> {
            (self.0)("ordens");
            vec![]
        }
        fn posicao(&self, _: Ativo) -> Option<NaConta> {
            (self.0)("posicao");
            None
        }
    }

    #[test]
    fn toda_chamada_a_dll_se_ve_de_fora_enquanto_nao_volta() {
        static MARCA: AtomicI64 = AtomicI64::new(0);
        let vistas = Arc::<Mutex<Vec<(&str, bool)>>>::default();
        let v = vistas.clone();
        let c = Marcada { conta: Porta(move |nome| trancar(&v).push((nome, MARCA.load(Relaxed) != 0))), desde: &MARCA, agora };
        let fora = || assert_eq!(MARCA.load(Relaxed), 0, "voltou: nada preso");
        let _ = c.enviar(Ativo::Win, Lado::Compra, 1, Tipo::Mercado);
        fora();
        let _ = (c.cancelar(1), fora(), c.alterar(1, 1, 1.0, 0.0), fora(), c.ordem(1), fora(), c.ordens(), fora(), c.posicao(Ativo::Win), fora());
        assert_eq!(*trancar(&vistas), ["enviar", "cancelar", "alterar", "ordem", "ordens", "posicao"].map(|x| (x, true)));
    }

    #[test]
    fn a_ordem_que_esperava_uma_chamada_presa_nao_sai_depois_do_fim() {
        static ACABOU: AtomicBool = AtomicBool::new(false);
        let ((entrou, dentro), (solta, solte), (avisos, _a), (notas, _n)) = (channel(), channel::<()>(), channel(), channel());
        let ((fim, _f), (motor, _m), (manda, rx)) = (channel(), channel(), channel());
        let conta = Porta(move |nome| {
            let _ = entrou.send(nome);
            let _ = solte.recv();
        });
        let e = Executor { conta, mapa: Arc::default(), motor, avisos, notas, fim, agora, so_olhar: false };
        let j = std::thread::spawn(move || e.rodar(rx, Duration::ZERO, &ACABOU));
        let sai = |r| manda.send(Ordem { nasceu: 0, o: Saida::Comando(Comando::Mercado { r, ativo: Ativo::Win, lado: Lado::Venda, qtd: 1 }) }).unwrap();
        sai(1);
        assert_eq!(dentro.recv(), Ok("enviar"));
        sai(2); // o motor deu a 1a por perdida e mandou outra
        ACABOU.store(true, Relaxed); // o vigia viu, e o programa esta' acabando
        let _ = (solta.send(()), solta.send(()));
        drop(manda);
        j.join().unwrap();
        assert_eq!(dentro.try_iter().count(), 0, "as duas saidas foram: a posicao virou");
    }
}
