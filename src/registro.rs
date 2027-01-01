//! O registro do dia, uma linha por acontecimento, no formato que a regua, o desempenho e o MCP ja' leem:
//! `hora,estrategia,evento,lado,preco,qtd,pos,pnl,obs`. Roda na propria thread: quem decide so' manda a nota.

use crate::dll::agora;
use crate::mapa::Mapa;
use crate::mesa::{Fato, Ns, Papel};
use crate::nucleo::Nucleo;
use crate::ponte::trancar;
use crate::relogio::{aaaammdd, dia_de, hms, segundo_do_dia};
use crate::tipos::*;
use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::Path;
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Como o ativo estava logo depois do acontecimento.
#[derive(Clone, Copy, Debug, Default)]
pub struct Foto {
    pub posicao: i64,
    pub medio: f64,
    /// o resultado do dia do ativo ja' realizado, com as taxas
    pub pnl: f64,
    pub ultimo: f64,
    pub dono: Option<Dono>,
    pub u: f64,
}
impl Foto {
    pub fn de(n: &Nucleo, a: Ativo) -> Foto {
        let m = &n.mesas[a as usize];
        Foto { posicao: m.posicao, medio: m.medio, pnl: m.realizado - n.aj.custo[a as usize] * m.contratos as f64, ultimo: m.ultimo,
               dono: m.dono, u: n.preparo().u }
    }
}

/// O que o envio devolveu.
#[derive(Clone, Copy, Debug)]
pub struct Enviada {
    pub r: Ref,
    pub volta: Result<i64, Option<i64>>,
    /// quando chegou o aviso que causou a ordem; quando a chamada comecou; quando voltou
    pub nasceu: Ns,
    pub antes: Ns,
    pub t: Ns,
}

#[derive(Clone, Debug)]
pub enum Nota {
    Fato(Ns, Fato, Foto),
    Enviada(Enviada),
    Linha { t: Ns, ativo: Option<Ativo>, ev: &'static str, obs: String },
    /// o motor pediu para mudar uma perna; `ok` = a DLL aceitou o pedido
    Alterada { t: Ns, r: Ref, qtd: i64, preco: f64, disparo: f64, ok: bool },
}

/// O ativo de um fato.
pub fn de_qual(f: &Fato) -> Ativo {
    match *f {
        Fato::Enviou { ativo, .. } | Fato::Executou { ativo, .. } | Fato::NaoExecutou { ativo, .. } | Fato::Saindo { ativo, .. }
        | Fato::Fechou { ativo, .. } | Fato::PorFora { ativo, .. } | Fato::Aviso { ativo, .. } | Fato::Atraso { ativo, .. }
        | Fato::Barrado { ativo, .. } => ativo,
    }
}

#[derive(Clone, Copy)]
struct Mandada {
    ativo: Ativo,
    papel: Papel,
    lado: Lado,
    qtd: i64,
    /// o nivel da perna, ou o preco na hora de decidir
    preco: f64,
    foto: Foto,
    saiu: Ns,
}

/// A operacao aberta de um ativo, para o resultado no fim.
#[derive(Clone, Copy, Default)]
struct Aberta {
    lado: i64,
    qtd: i64,
    medio: f64,
}

pub fn motivo(m: Option<Motivo>, dono: Option<Dono>) -> String {
    let d = dono.map_or("sem_dono", Dono::nome);
    match m {
        Some(Motivo::Stop) => "oco_stop".into(),
        Some(Motivo::Alvo) => "oco_gain".into(),
        Some(Motivo::Trailing) => format!("{d}_trailing"),
        Some(Motivo::Piso) => format!("{d}_piso"),
        Some(Motivo::Prazo) => format!("{d}_prazo"),
        Some(Motivo::Zeragem) => "zeragem_eod".into(),
        Some(Motivo::Operador) => "operador".into(),
        Some(Motivo::MetaDoDia) => "meta_dia".into(),
        Some(Motivo::PerdaDoDia) => "liquidacao_capital".into(),
        Some(Motivo::Liquidacao) => "liquidacao_total".into(),
        Some(Motivo::Gestao) => "gestao_de_risco".into(),
        Some(Motivo::Residuo) => "residuo".into(),
        Some(Motivo::Reinicio) => format!("{d}_reinicio"),
        None => "sem_motivo".into(),
    }
}

pub fn data_e_hora(t: Ns) -> String {
    let ms = t / 1_000_000;
    let (d, s) = (aaaammdd(dia_de(ms)), segundo_do_dia(ms));
    format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}", d / 10_000, d / 100 % 100, d % 100, s / 3600, s / 60 % 60, s % 60)
}

/// O nome de cada ativo no registro e no retrato.
pub const ESTRATEGIA: [&str; N_ATIVOS] = ["winfut", "wdo", "bit"];
fn lado(l: Lado) -> &'static str {
    if l == Lado::Compra { "COMPRA" } else { "VENDA" }
}

pub struct Registro {
    mapa: Arc<Mutex<Mapa>>,
    mandadas: HashMap<Ref, Mandada>,
    /// o envio que voltou antes de a nota da decisao chegar aqui
    cedo: HashMap<Ref, Enviada>,
    abertas: [Aberta; N_ATIVOS],
}

impl Registro {
    pub fn novo(mapa: Arc<Mutex<Mapa>>) -> Registro {
        Registro { mapa, mandadas: HashMap::new(), cedo: HashMap::new(), abertas: Default::default() }
    }

    fn id(&self, r: Ref) -> String {
        trancar(&self.mapa).local(r).map_or("?".into(), |x| x.to_string())
    }

    /// As linhas de uma nota.
    pub fn linhas(&mut self, nota: Nota) -> Vec<String> {
        let mut v = vec![];
        let mut poe = |t: Ns, ativo: Option<Ativo>, ev: &str, l: &str, preco: f64, qtd: i64, f: &Foto, obs: String| {
            v.push(format!("{},{},{ev},{l},{preco},{qtd},{},{:.2},{}", data_e_hora(t), ativo.map_or("MOTOR", |a| ESTRATEGIA[a as usize]),
                           f.posicao, f.pnl, obs.replace(',', ";").replace(['\r', '\n'], " ")));
        };
        match nota {
            Nota::Linha { t, ativo, ev, obs } => poe(t, ativo, ev, "", 0.0, 0, &Foto::default(), obs),
            Nota::Enviada(e) => {
                if let Some(m) = self.mandadas.get_mut(&e.r) {
                    m.saiu = e.antes;
                    let m = *m;
                    self.enviada(e, m, &mut poe);
                } else {
                    self.cedo.insert(e.r, e);
                }
            }
            Nota::Alterada { t, r, qtd, preco, disparo, ok } => {
                let id = self.id(r);
                let Some(m) = self.mandadas.get_mut(&r) else { return v };
                let novo = if disparo > 0.0 { disparo } else { preco };
                let (de, x) = (m.preco, m.qtd);
                if ok {
                    (m.preco, m.qtd) = (novo, qtd);
                }
                let (ativo, papel, l) = (m.ativo, m.papel, m.lado);
                poe(t, Some(ativo), if ok { "OCO_PERNA_ALTERADA" } else { "OCO_PERNA_NAO_ALTEROU" }, lado(l), novo, qtd, &Foto::default(),
                    format!("id={id} {}: de {de} x{x} para {novo} x{qtd}", papel.nome()));
            }
            Nota::Fato(t, f, foto) => {
                let a = de_qual(&f);
                let i = a as usize;
                match f {
                    Fato::Enviou { ativo, r, papel, lado, qtd, preco } => {
                        let preco = if preco > 0.0 { preco } else { foto.ultimo };
                        let mut m = Mandada { ativo, papel, lado, qtd, preco, foto, saiu: t };
                        if let Some(e) = self.cedo.remove(&r) {
                            m.saiu = e.antes;
                            self.enviada(e, m, &mut poe);
                        }
                        self.mandadas.insert(r, m);
                    }
                    Fato::Executou { r, papel, lado: l, qtd, preco, pedido, .. } => {
                        let id = self.id(r);
                        let abre = matches!(papel, Papel::Entrada | Papel::Dobra);
                        let m = self.mandadas.get(&r).copied();
                        let logado = if pedido > 0.0 { pedido } else { m.map_or(preco, |m| m.preco) };
                        if abre {
                            let quem = foto.dono.map_or("manual", Dono::nome);
                            let o_que = if papel == Papel::Dobra { "_dobra" } else { "" };
                            poe(t, Some(a), "ENTRADA", lado(l), logado, qtd, &foto, format!("id={id} {quem}{o_que} u={}", foto.u));
                        } else if foto.posicao != 0 {
                            let ev = if matches!(papel, Papel::Stop | Papel::Alvo) { "SAIDA_PARCIAL_OCO" } else { "SAIDA_PARCIAL" };
                            poe(t, Some(a), ev, lado(l), preco, qtd, &foto, format!("{} | id={id} executou {qtd}; pos agora {}", papel.nome(), foto.posicao));
                        }
                        // uma perna fica horas no livro: o tempo dela nao e' o de uma confirmacao
                        let ate = m.filter(|_| pedido == 0.0).map_or(String::new(), |m| format!(" [ate confirmar {}ms]", (t - m.saiu) / 1_000_000));
                        poe(t, Some(a), "PRECO_REAL", lado(l), preco, qtd, &Foto { posicao: 0, ..foto },
                            format!("{} id={id} preco_logado={logado} preco_real={preco} diff={:+}pts{ate}",
                                    if abre { "ENTRADA" } else { "SAIDA" }, (logado - preco) * l.f()));
                    }
                    Fato::NaoExecutou { r, papel, recusada, .. } => {
                        let (id, m) = (self.id(r), self.mandadas.get(&r).copied());
                        let perna = matches!(papel, Papel::Stop | Papel::Alvo);
                        let ev = match papel {
                            _ if perna && recusada => "OCO_PERNA_RECUSADA",
                            _ if perna => "OCO_PERNA_CANCELADA",
                            Papel::Entrada | Papel::Dobra => "ENTRADA_NAO_SAIU",
                            _ => "SAIDA_DESFEITA",
                        };
                        let q = m.map_or(0, |m| m.qtd);
                        poe(t, Some(a), ev, "", m.map_or(0.0, |m| m.preco), q, &foto,
                            format!("id={id} {} {}: executada 0 de {q}; pos agora {}", papel.nome(),
                                    if recusada { "recusada" } else { "cancelada" }, foto.posicao));
                    }
                    Fato::Saindo { motivo: m, posicao, .. } => {
                        poe(t, Some(a), "SAIDA_PEDIDA", "", foto.ultimo, posicao.abs(), &foto, motivo(Some(m), foto.dono));
                    }
                    Fato::Fechou { dono, reais, motivo: m, .. } => {
                        let o = std::mem::take(&mut self.abertas[i]);
                        let (l, q) = (Lado::de(o.lado), o.qtd.max(1));
                        let pts = reais / (a.reais_por_ponto() * q as f64);
                        let saiu = o.medio + l.f() * pts;
                        let fora = m == Some(Motivo::Operador);
                        poe(t, Some(a), "SAIDA", "", (saiu * 100.0).round() / 100.0, q, &Foto { posicao: 0, ..foto },
                            format!("{} | {}", motivo(m, dono), if fora { "pedida pelo operador, aqui ou por fora" } else { "confirmada pela propria ordem" }));
                        poe(t, Some(a), "RESULTADO_REAL", lado(l.oposto()), (saiu * 100.0).round() / 100.0, q, &Foto { posicao: 0, ..foto },
                            format!("operacao {} {q} {:.1} -> {saiu:.1} = {pts:+.1}pts (precos de EXECUCAO)", lado(l), o.medio));
                    }
                    Fato::PorFora { antes, agora, .. } => {
                        poe(t, Some(a), if antes == 0 { "ADOCAO_AUTOMATICA_DESKTOP" } else { "POSICAO_MUDOU_POR_FORA" }, "", foto.medio,
                            agora.abs(), &foto, format!("a posicao foi de {antes} para {agora} fora do motor"));
                    }
                    Fato::Atraso { r, dono, papel, faixa, .. } => {
                        let quanto = faixa.map_or("a fita nao mostrou a execucao".into(), |(x, y)| format!("{x} a {y} ms"));
                        poe(t, Some(a), "ATRASO_BOLSA", "", 0.0, 0, &foto,
                            format!("id={} {} {}: {quanto} do negocio do sinal ao da execucao; pela hora da bolsa", self.id(r), dono.nome(), papel.nome()));
                    }
                    Fato::Barrado { dono, lado: l, ms, motivo: m, .. } => {
                        poe(t, Some(a), "SINAL_BARRADO", lado(l), foto.ultimo, 0, &foto, format!("{} das {}: {m}", dono.nome(), hms(ms)));
                    }
                    Fato::Aviso { texto, .. } => poe(t, Some(a), "AVISO", "", 0.0, 0, &foto, texto.into()),
                }
                if foto.posicao != 0 {
                    let o = &mut self.abertas[i];
                    if o.lado != foto.posicao.signum() {
                        *o = Aberta { lado: foto.posicao.signum(), ..Default::default() };
                    }
                    (o.qtd, o.medio) = (o.qtd.max(foto.posicao.abs()), foto.medio);
                }
            }
        }
        v
    }

    fn enviada(&self, e: Enviada, m: Mandada, poe: &mut impl FnMut(Ns, Option<Ativo>, &str, &str, f64, i64, &Foto, String)) {
        let ms = |x: Ns| x as f64 / 1e6;
        let reacao = format!("[reacao {:.3}ms = motor {:.3} + envio {:.3}]", ms(e.t - e.nasceu), ms(e.antes - e.nasceu), ms(e.t - e.antes));
        let perna = matches!(m.papel, Papel::Stop | Papel::Alvo);
        let (ev, obs) = match e.volta {
            Err(c) => ("ORDEM_NAO_SAIU", format!("{}: {} {reacao}", m.papel.nome(), c.map_or("excecao da DLL".into(), |c| format!("codigo {c}")))),
            Ok(id) if perna => ("OCO_PERNA_ENVIADA", format!("id={id} {} na corretora para a posicao {} {reacao}", m.papel.nome(), m.foto.posicao)),
            Ok(id) => ("ORDEM_ENVIADA", format!("id={id} {} {} u={} {reacao}", m.foto.dono.map_or("manual", Dono::nome), m.papel.nome(), m.foto.u)),
        };
        poe(e.t, Some(m.ativo), ev, lado(m.lado), m.preco, m.qtd, &m.foto, obs);
    }
}

/// O arquivo preso por mais que isto se diz ao operador.
const PRESO: Duration = Duration::from_millis(if cfg!(test) { 200 } else { 10_000 });

/// A thread do registro. O arquivo primeiro; a tela so' recebe o que couber, porque uma janela parada segura quem escreve nela.
pub fn escrever(rx: Receiver<Nota>, arquivo: &Path, mapa: Arc<Mutex<Mapa>>, tela: SyncSender<String>) {
    let mut r = Registro::novo(mapa);
    let mut f: Option<File> = None;
    // o que ainda nao foi: outro programa pode estar com o arquivo preso, ou o disco cheio. Espera o que for preciso
    let mut falta: Vec<u8> = Vec::new();
    let mut preso: Option<Instant> = None;
    let mut dito = false;
    loop {
        let vez = Duration::from_millis(if falta.is_empty() { 1000 } else { 50 });
        let mut notas = match rx.recv_timeout(vez) {
            Ok(n) => std::iter::once(n).chain(rx.try_iter()).collect(),
            Err(RecvTimeoutError::Timeout) => vec![],
            Err(RecvTimeoutError::Disconnected) if falta.is_empty() => return,
            Err(RecvTimeoutError::Disconnected) => {
                std::thread::sleep(vez);
                vec![]
            }
        };
        if !dito && preso.is_some_and(|t| t.elapsed() >= PRESO) {
            dito = true;
            let obs = format!("*** nao consigo gravar em {}: feche o programa que o segura, ou libere espaco no disco. As linhas esperam ***", arquivo.display());
            notas.push(Nota::Linha { t: agora(), ativo: None, ev: "REGISTRO_PRESO", obs });
        }
        for l in notas.into_iter().flat_map(|n| r.linhas(n)) {
            // tres linhas por minuto que so' a regua le: na janela, elas esconderiam o resto
            if !l.contains(",RESULTADO_DIA_RAW_") {
                let _ = tela.try_send(l.clone());
            }
            falta.extend(l.as_bytes());
            falta.extend(b"\r\n");
        }
        match gravar_o_que_falta(&mut f, arquivo, &mut falta) {
            Ok(()) => (preso, dito) = (None, false),
            Err(_) => {
                f = None;
                preso.get_or_insert_with(Instant::now);
            }
        }
    }
}

/// Tira de `falta` o que foi ao arquivo, tambem se foi so' um pedaco: na volta ele nao vai de novo.
fn gravar_o_que_falta(f: &mut Option<File>, arquivo: &Path, falta: &mut Vec<u8>) -> io::Result<()> {
    while !falta.is_empty() {
        if f.is_none() {
            *f = Some(OpenOptions::new().create(true).append(true).open(arquivo)?);
        }
        match f.as_mut().map_or(Ok(0), |f| f.write(falta))? {
            0 => return Err(io::ErrorKind::WriteZero.into()),
            n => drop(falta.drain(..n)),
        }
    }
    Ok(())
}

#[cfg(test)]
mod testes {
    use super::*;

    const T: Ns = 1_797_344_430_125 * 1_000_000; // 15/12/2026 11:20:30

    #[test]
    fn a_operacao_inteira_no_formato_que_a_regua_le() {
        let mapa = Arc::new(Mutex::new(Mapa::default()));
        trancar(&mapa).por(1, 126122100000001);
        let mut r = Registro::novo(mapa);
        let a = Ativo::Win;
        let f = |posicao, medio, pnl, ultimo, dono| Foto { posicao, medio, pnl, ultimo, dono, u: 2500.0 };
        let (d, nome) = (Some(Dono::TODOS[0]), Dono::TODOS[0].nome());
        // o envio pode voltar antes da nota da decisao
        assert!(r.linhas(Nota::Enviada(Enviada { r: 1, volta: Ok(126122100000001), nasceu: T, antes: T + 50_000, t: T + 450_000 })).is_empty());
        let v = r.linhas(Nota::Fato(T, Fato::Enviou { ativo: a, r: 1, papel: Papel::Entrada, lado: Lado::Venda, qtd: 1, preco: 0.0 }, f(0, 0.0, -7.5, 150085.0, d)));
        assert_eq!(v, [format!("2026-12-15 11:20:30,winfut,ORDEM_ENVIADA,VENDA,150085,1,0,-7.50,id=126122100000001 {nome} entrada u=2500 [reacao 0.450ms = motor 0.050 + envio 0.400]")]);
        let v = r.linhas(Nota::Fato(T + 20_000_000, Fato::Executou { ativo: a, r: 1, papel: Papel::Entrada, lado: Lado::Venda, qtd: 1, preco: 150080.0, pedido: 0.0 },
                                    f(-1, 150080.0, -7.75, 150085.0, d)));
        assert_eq!(v[0], format!("2026-12-15 11:20:30,winfut,ENTRADA,VENDA,150085,1,-1,-7.75,id=126122100000001 {nome} u=2500"));
        assert_eq!(v[1], "2026-12-15 11:20:30,winfut,PRECO_REAL,VENDA,150080,1,0,-7.75,ENTRADA id=126122100000001 preco_logado=150085 preco_real=150080 diff=-5pts [ate confirmar 19ms]");
        let v = r.linhas(Nota::Fato(T + 90_000_000_000, Fato::Fechou { ativo: a, dono: d, reais: -20.0, contratos: 2, motivo: Some(Motivo::Stop) },
                                    f(0, 0.0, -27.75, 150180.0, None)));
        assert_eq!(v[0], "2026-12-15 11:22:00,winfut,SAIDA,,150180,1,0,-27.75,oco_stop | confirmada pela propria ordem");
        assert_eq!(v[1], "2026-12-15 11:22:00,winfut,RESULTADO_REAL,COMPRA,150180,1,0,-27.75,operacao VENDA 1 150080.0 -> 150180.0 = -100.0pts (precos de EXECUCAO)");
    }

    #[test]
    fn a_perna_que_muda_e_o_sinal_barrado_ficam_no_log() {
        let mapa = Arc::new(Mutex::new(Mapa::default()));
        trancar(&mapa).por(2, 77);
        let mut r = Registro::novo(mapa);
        let f = Foto { posicao: 1, medio: 167_500.0, pnl: 0.0, ultimo: 167_500.0, dono: None, u: 0.0 };
        r.linhas(Nota::Fato(T, Fato::Enviou { ativo: Ativo::Win, r: 2, papel: Papel::Stop, lado: Lado::Venda, qtd: 1, preco: 167_425.0 }, f));
        let muda = |disparo, qtd, ok| Nota::Alterada { t: T, r: 2, qtd, preco: disparo - 100.0, disparo, ok };
        let v = r.linhas(muda(167_375.0, 2, true));
        assert_eq!(v, [format!("2026-12-15 11:20:30,winfut,OCO_PERNA_ALTERADA,VENDA,167375,2,0,0.00,id=77 {}: de 167425 x1 para 167375 x2", Papel::Stop.nome())]);
        let v = r.linhas(muda(167_300.0, 2, false));
        assert!(v[0].contains("OCO_PERNA_NAO_ALTEROU") && v[0].ends_with("de 167375 x2 para 167300 x2"), "{v:?}");
        assert!(r.linhas(muda(167_400.0, 2, true))[0].ends_with("de 167375 x2 para 167400 x2"), "o recusado nao muda o nivel guardado");
        let d = Dono::TODOS[0];
        let v = r.linhas(Nota::Fato(T, Fato::Barrado { ativo: Ativo::Win, dono: d, lado: Lado::Compra, ms: T / 1_000_000, motivo: "sem margem para a ordem" }, f));
        assert_eq!(v, [format!("2026-12-15 11:20:30,winfut,SINAL_BARRADO,COMPRA,167500,0,1,0.00,{} das 11:20:30.125: sem margem para a ordem", d.nome())]);
    }

    #[test]
    fn com_o_arquivo_preso_as_linhas_esperam_e_nenhuma_se_perde() {
        let arq = std::env::temp_dir().join(format!("rtrader_registro_preso_{}", std::process::id()));
        let _ = std::fs::remove_file(&arq);
        std::fs::create_dir_all(&arq).unwrap(); // uma pasta no lugar dele: nao abre
        let ((manda, rx), (tela, _janela)) = (std::sync::mpsc::channel(), std::sync::mpsc::sync_channel(100));
        let grava = { let arq = arq.clone(); std::thread::spawn(move || escrever(rx, &arq, Arc::default(), tela)) };
        let linha = |obs: &str| manda.send(Nota::Linha { t: T, ativo: None, ev: "TESTE", obs: obs.into() }).unwrap();
        linha("a primeira");
        std::thread::sleep(PRESO + Duration::from_millis(300));
        linha("a segunda");
        std::fs::remove_dir(&arq).unwrap();
        drop(manda);
        grava.join().unwrap(); // acaba depois de gravar o que faltava
        let texto = std::fs::read_to_string(&arq).unwrap();
        let quantas = |x: &str| texto.lines().filter(|l| l.contains(x)).count();
        assert_eq!((quantas("a primeira"), quantas("REGISTRO_PRESO"), quantas("a segunda")), (1, 1, 1), "{texto}");
        std::fs::remove_file(&arq).unwrap();
    }

    #[test]
    fn a_perna_que_andou_conta_do_nivel_em_que_estava() {
        let mut r = Registro::novo(Arc::default());
        let f = Foto { posicao: 0, medio: 0.0, pnl: 0.0, ultimo: 166980.0, dono: None, u: 0.0 };
        r.linhas(Nota::Fato(T, Fato::Enviou { ativo: Ativo::Win, r: 2, papel: Papel::Stop, lado: Lado::Venda, qtd: 1, preco: 165480.0 }, f));
        let v = r.linhas(Nota::Fato(T + 3_000_000_000, Fato::Executou { ativo: Ativo::Win, r: 2, papel: Papel::Stop, lado: Lado::Venda, qtd: 1, preco: 166975.0,
                                                                        pedido: 166980.0 }, f));
        assert!(v[0].ends_with("SAIDA id=? preco_logado=166980 preco_real=166975 diff=-5pts"), "{}", v[0]);
    }

    #[test]
    fn a_virgula_nao_quebra_a_linha() {
        let mut r = Registro::novo(Arc::default());
        let v = r.linhas(Nota::Linha { t: T, ativo: None, ev: "X", obs: "a, b\nc".into() });
        assert_eq!(v, ["2026-12-15 11:20:30,MOTOR,X,,0,0,0,0.00,a; b c"]);
    }
}
