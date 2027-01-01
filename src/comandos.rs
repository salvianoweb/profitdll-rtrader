//! Os comandos ao vivo do MCP, com os nomes, os campos e as respostas do motor atual.
//!
//! Todo ajuste passa por uma tabela so', com tres camadas: o padrao, o permanente (vale em toda subida) e o da sessao (o
//! pregao). Vale a mais alta que existir. Dela saem o listar, o remover e o restaurar, sem codigo para cada ajuste.

use crate::ajustes::Ajustes;
use crate::conta::Modalidade;
use crate::gestao::Protecoes;
use crate::json::J;
use crate::mesa::{Fato, Ns};
use crate::nucleo::{Depois, Nucleo, OrdemManual, Rajada};
use crate::obj;
use crate::relogio::{hora, inicio_do_dia, segundo_do_dia};
use crate::tipos::*;
use std::collections::BTreeMap;

const MS: Ns = 1_000_000;
const S: Ns = 1000 * MS;
const MIN: Ns = 60 * S;
/// Sair, e a linha de comando sobe de novo com a outra conta.
pub const OUTRA_CONTA: i32 = 76;
/// Trocar de conta sem sair: a fita do dia e os sinais seguem.
pub const TROCAR: i32 = 77;

/// O que so' quem fala com a DLL (ou com o processo) pode fazer.
#[derive(Clone, Debug, PartialEq)]
pub enum Externo {
    /// uma ordem pelo id da corretora, do motor ou de fora
    CancelarId(String),
    CancelarAtivo(Ativo),
    AlterarId { id: String, preco: Option<f64>, stop: Option<f64>, qtd: Option<i64> },
    /// sair com este codigo (`OUTRA_CONTA` = a linha de comando sobe com ela), ou `TROCAR` sem sair
    Encerrar { codigo: i32, motivo: String, conta: Option<String> },
}

#[derive(Clone, Copy, Debug, Default)]
struct Camadas {
    padrao: f64,
    permanente: Option<f64>,
    sessao: Option<f64>,
}
impl Camadas {
    fn vale(&self) -> f64 {
        self.sessao.or(self.permanente).unwrap_or(self.padrao)
    }
}

pub struct Comandos {
    tabela: BTreeMap<String, Camadas>,
    /// ha' permanente novo para gravar
    pub gravar: bool,
    /// a conta e' de dinheiro: a rajada pede `confirmar`
    pub real: bool,
    pub modo: Modalidade,
    validade_min: f64,
}

/// Onde cada comando age.
pub struct Mundo<'a> {
    pub n: &'a mut Nucleo,
    pub agora: Ns,
    pub out: &'a mut Vec<Comando>,
    pub fatos: &'a mut Vec<Fato>,
    pub fora: &'a mut Vec<Externo>,
}

type R = Result<J, String>;
const CAMPOS: [&str; 10] = ["stop_preco", "gain_preco", "stop_pts", "gain_pts", "piso_ganho_reais", "piso_ganho_pts",
    "piso_gatilho_reais", "piso_gatilho_pts", "trail_gatilho_pts", "trail_dist_pts"];

fn campo(p: &mut Protecoes, k: usize) -> &mut Option<f64> {
    [&mut p.stop_preco, &mut p.gain_preco, &mut p.stop_pts, &mut p.gain_pts, &mut p.piso_ganho_reais, &mut p.piso_ganho_pts,
     &mut p.piso_gatilho_reais, &mut p.piso_gatilho_pts, &mut p.trail_gatilho_pts, &mut p.trail_dist_pts]
        .into_iter().nth(k).unwrap()
}

/// As protecoes que vieram num comando, e o objeto que as mostra. Zero ou vazio = nao veio.
pub fn protecoes(c: &J) -> Protecoes {
    let mut p = Protecoes::default();
    for (k, nome) in CAMPOS.iter().enumerate() {
        *campo(&mut p, k) = c.get(nome).num().filter(|x| *x != 0.0);
    }
    p
}
pub fn mostra(mut p: Protecoes) -> J {
    let v = CAMPOS.iter().enumerate().filter_map(|(k, n)| campo(&mut p, k).map(|x| (n.to_string(), J::Num(x))));
    J::Obj(v.collect())
}

fn ativo(c: &J) -> Result<Ativo, String> {
    let nome = ["label", "ativo", "estrategia", "ticker"].iter().map(|k| c.get(k).texto()).find(|s| !s.is_empty()).unwrap_or("WIN");
    let nome = nome.trim_start_matches("agente_").trim_start_matches("AGENTE_");
    Ativo::de(nome).ok_or_else(|| format!("{nome}: o RTrader opera WIN, WDO e BIT"))
}
fn sinal(c: &J) -> Result<Dono, String> {
    let nome = c.get("sinal").texto();
    dono(nome).ok_or_else(|| format!("sinal '{nome}' desconhecido. Validos: {}", Dono::TODOS.map(Dono::nome).join(", ")))
}
/// Pelo nome inteiro, ou sem a versao do fim (`x15` = `x15a05`): o MCP do motor antigo so' conhece o nome curto.
fn dono(nome: &str) -> Option<Dono> {
    let nome = nome.to_lowercase();
    let curto = |d: &Dono| d.nome().strip_prefix(&nome).is_some_and(|r| nome.ends_with(|c: char| c.is_ascii_digit()) && r.starts_with(|c: char| c.is_ascii_alphabetic()));
    Dono::TODOS.into_iter().find(|d| d.nome() == nome).or_else(|| Dono::TODOS.into_iter().find(curto))
}
fn lado(c: &J) -> Result<Lado, String> {
    let j = if *c.get("lado") == J::Nulo { c.get("atributo") } else { c.get("lado") };
    match (j.int(), j.texto().to_uppercase().as_str()) {
        (Some(1), _) | (_, "COMPRA" | "C" | "BUY") => Ok(Lado::Compra),
        (Some(-1), _) | (_, "VENDA" | "V" | "SELL") => Ok(Lado::Venda),
        _ => Err("lado tem que ser +1 (compra) ou -1 (venda)".into()),
    }
}
fn positivo(c: &J, k: &str, senao: Option<i64>) -> Result<i64, String> {
    let v = if *c.get(k) == J::Nulo { senao } else { c.get(k).int() };
    v.filter(|x| *x > 0).ok_or_else(|| format!("{k} tem que ser um inteiro > 0"))
}
/// Ausente ou null = mercado. Um limite explicito nunca pode virar o sentinela zero.
fn preco_limite(c: &J, a: Ativo, lado: Lado) -> Result<Option<f64>, String> {
    let v = c.get("preco_limite");
    if *v == J::Nulo {
        return Ok(None);
    }
    let erro = "preco_limite invalido: informe ao menos um tick ou omita para mercado";
    let tick = a.tick();
    let p = v.num().filter(|x| !matches!(v, J::Bool(_)) && *x >= tick).ok_or(erro)? / tick;
    // Arredonda para o lado que nao paga mais caro nem vende mais barato.
    let preco = if lado == Lado::Compra { p.floor() } else { p.ceil() } * tick;
    if !preco.is_finite() || preco < tick {
        return Err(erro.into());
    }
    Ok(Some(preco))
}
fn hhmm(s: i64) -> String {
    format!("{:02}:{:02}", s / 3600, s / 60 % 60)
}
fn hora_de(c: &J, k: &str, agora: Ns) -> Result<Option<Ns>, String> {
    match c.get(k).texto() {
        "" => Ok(None),
        t => hora(t).map(|s| Some((inicio_do_dia(agora / MS) + s * 1000) * MS)).ok_or(format!("{k} invalida ('{t}'): use HH:MM")),
    }
}

impl Comandos {
    /// `permanentes` = as linhas "chave=valor" gravadas; aplica todas. Devolve o que nao entrou.
    pub fn novo(n: &mut Nucleo, permanentes: &str, real: bool) -> (Comandos, Vec<String>) {
        let modo = if real { Modalidade::Real } else { Modalidade::Simulador };
        let mut c = Comandos { tabela: BTreeMap::new(), gravar: false, real, modo, validade_min: 15.0 };
        let mut ruins = Vec::new();
        for l in permanentes.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
            let r = l.split_once('=').ok_or("sem '='".to_string()).and_then(|(k, v)| {
                c.definir(n, k.trim(), Some(numero(v).ok_or("valor")?), true)
            });
            if let Err(e) = r {
                ruins.push(format!("{l}: {e}"));
            }
        }
        c.gravar = false;
        (c, ruins)
    }

    /// O arquivo dos permanentes.
    pub fn permanentes(&self) -> String {
        self.tabela.iter().filter_map(|(k, v)| v.permanente.map(|x| format!("{k}={x}\n"))).collect()
    }

    /// Os ajustes da sessao, para o reinicio no meio do pregao.
    pub fn sessao(&self) -> J {
        J::Obj(self.tabela.iter().filter_map(|(k, x)| x.sessao.map(|v| (k.clone(), J::Num(v)))).collect())
    }
    pub fn retomar_sessao(&mut self, n: &mut Nucleo, j: &J) {
        if let J::Obj(v) = j {
            for (k, x) in v {
                let _ = self.definir(n, k, x.num(), false);
            }
        }
    }

    /// O pregao acabou: os ajustes da sessao caem.
    pub fn virar_o_dia(&mut self, n: &mut Nucleo) {
        let chaves: Vec<String> = self.tabela.iter().filter(|x| x.1.sessao.is_some()).map(|x| x.0.clone()).collect();
        for k in chaves {
            let _ = self.definir(n, &k, None, false);
        }
    }

    // -------------------------------------------------------------------------------------------- a tabela dos ajustes
    /// Muda uma camada (`None` = apaga) e aplica o que passa a valer. Se o valor nao presta, nada muda.
    fn definir(&mut self, n: &mut Nucleo, chave: &str, valor: Option<f64>, permanente: bool) -> Result<f64, String> {
        let mut c = match self.tabela.get(chave) {
            Some(c) => *c,
            None => Camadas { padrao: self.ler(n, chave)?, ..Default::default() },
        };
        if permanente {
            c.permanente = valor;
            c.sessao = None; // o permanente dito agora vale agora
        } else {
            c.sessao = valor;
        }
        self.aplicar(n, chave, c.vale())?;
        self.gravar |= permanente;
        self.tabela.insert(chave.into(), c);
        Ok(c.vale())
    }

    fn ler(&self, n: &mut Nucleo, chave: &str) -> Result<f64, String> {
        self.tocar(n, chave, None)
    }
    fn aplicar(&mut self, n: &mut Nucleo, chave: &str, v: f64) -> Result<(), String> {
        if chave == "ordem_validade_min" {
            self.validade_min = v.max(0.0);
            return Ok(());
        }
        self.tocar(n, chave, Some(v)).map(|_| ())
    }

    /// Le (`None`) ou muda o valor de uma chave: "nome", "nome|WIN", "nome|<sinal>" ou "protecao|manual|stop_pts".
    fn tocar(&self, n: &mut Nucleo, chave: &str, v: Option<f64>) -> Result<f64, String> {
        let mut p = chave.split('|');
        let (nome, alvo, extra) = (p.next().unwrap_or(""), p.next(), p.next());
        let (a, d) = (alvo.and_then(Ativo::de), alvo.and_then(dono));
        let nao = || format!("nao conheco o ajuste '{chave}'");
        if Ajustes::NOMES.contains(&nome) {
            if let Some(v) = v {
                n.aj.mudar(nome, a, v)?;
            }
            return n.aj.ler(nome, a).ok_or_else(|| format!("'{nome}' exige o ativo (WIN, WDO ou BIT)"));
        }
        macro_rules! caixa {
            ($campo:expr, $ok:expr, $faixa:literal) => {{
                if let Some(v) = v {
                    if !$ok(v) {
                        return Err(format!("{nome}: {v} nao serve ({})", $faixa));
                    }
                    $campo = v;
                }
                Ok($campo)
            }};
        }
        match (nome, a, d) {
            ("perda_maxima_dia", Some(a), _) => caixa!(n.limite_ativo[a as usize].perda, |v: f64| v > 0.0, "R$, > 0"),
            ("meta_ganho_dia", Some(a), _) => caixa!(n.limite_ativo[a as usize].meta, |v: f64| v > 0.0, "R$, > 0"),
            ("perda_maxima_dia", _, Some(d)) => caixa!(n.limite_dono[d as usize].perda, |v: f64| v > 0.0, "R$, > 0"),
            ("meta_ganho_dia", _, Some(d)) => caixa!(n.limite_dono[d as usize].meta, |v: f64| v > 0.0, "R$, > 0"),
            ("sinal_ligado", _, Some(d)) => {
                if let Some(v) = v {
                    n.ligado[d as usize] = v != 0.0;
                    if v != 0.0 {
                        n.religar(d);
                    }
                }
                Ok(f64::from(n.ligado[d as usize]))
            }
            ("hora_ini", _, Some(d)) | ("hora_fim", _, Some(d)) => {
                let j = &mut n.janela[d as usize];
                let x = if nome == "hora_ini" { &mut j.0 } else { &mut j.1 };
                if let Some(v) = v {
                    *x = Some(v as i64).filter(|x| (0..=86_400).contains(x)).ok_or("hora fora do dia")?;
                }
                Ok(*x as f64)
            }
            // o adiamento nunca entra no leilao de fechamento; negativo = desligada
            ("zeragem", Some(a), _) => {
                if let Some(v) = v {
                    let limite = [18 * 3600 + 24 * 60, 18 * 3600 + 24 * 60, 19 * 3600 + 55 * 60][a as usize];
                    n.zeragem[a as usize] = (v >= 0.0).then_some((v as i64).min(limite));
                }
                Ok(n.zeragem[a as usize].map_or(-1.0, |x| x as f64))
            }
            ("qtd", _, Some(d)) if d.sinal() => {
                if let Some(v) = v {
                    n.qtd[d as usize] = Some(v.round() as i64).filter(|q| *q >= 1).ok_or("a quantidade tem que ser >= 1")?;
                }
                Ok(n.qtd[d as usize] as f64)
            }
            ("protecao", _, Some(d)) => {
                let k = extra.and_then(|e| CAMPOS.iter().position(|c| *c == e)).ok_or_else(nao)?;
                let x = campo(&mut n.protecoes[d as usize], k);
                if let Some(v) = v {
                    *x = Some(v).filter(|v| *v != 0.0);
                }
                Ok(x.unwrap_or(0.0))
            }
            _ if chave == "ordem_validade_min" => Ok(self.validade_min),
            _ => Err(nao()),
        }
    }

    // -------------------------------------------------------------------------------------------- os comandos
    /// O pedido inteiro do MCP: `{"id", "comandos": [...]}`.
    pub fn atender(&mut self, w: &mut Mundo, pedido: &J) -> J {
        let r = pedido.get("comandos").lista().iter().map(|c| self.um(w, c)).collect::<Vec<_>>();
        obj! {"id" => pedido.get("id").texto(), "resultados" => r}
    }

    pub fn um(&mut self, w: &mut Mundo, c: &J) -> J {
        let acao = c.get("acao").texto();
        let mut v = vec![("acao".to_string(), J::from(acao))];
        match self.fazer(w, acao, c) {
            Ok(J::Obj(r)) => {
                if !r.iter().any(|x| x.0 == "ok") {
                    v.push(("ok".into(), J::Bool(true)));
                }
                v.extend(r);
            }
            Ok(_) => v.push(("ok".into(), J::Bool(true))),
            Err(e) => v.extend([("ok".into(), J::Bool(false)), ("erro".into(), J::Texto(e))]),
        }
        J::Obj(v)
    }

    /// Um ajuste pelo nome: `valor` "padrao" (ou vazio) apaga a camada.
    fn ajustar(&mut self, w: &mut Mundo, c: &J, chave: String, valor: Option<f64>, permanente: bool) -> R {
        let vale = self.definir(w.n, &chave, valor, permanente)?;
        let k = self.tabela[&chave];
        w.n.reconferir(w.agora, w.out, w.fatos);
        Ok(obj! {"atributo" => c.get("atributo").texto(), "ajuste" => chave, "valor" => vale, "novo_valor" => vale,
                 "padrao" => k.padrao, "permanente" => permanente,
                 "escopo_temporal" => if permanente { "PERMANENTE" } else { "SESSAO - vale ate' o fim do pregao" }})
    }

    fn fazer(&mut self, w: &mut Mundo, acao: &str, c: &J) -> R {
        let perm = c.get("permanente").sim();
        let valor = c.get("valor");
        match acao {
            // ------------------------------------------------------------------------------------ as ordens do operador
            "ordem_manual" | "enviar_ordem" => {
                let a = ativo(c)?;
                let l = lado(c)?;
                let q = if *c.get("qtd") == J::Nulo && !c.get("estrategia").texto().is_empty() { "valor" } else { "qtd" };
                let p = preco_limite(c, a, l)?.unwrap_or(0.0);
                let mut o = OrdemManual::nova(l, positivo(c, q, Some(1))?, p, w.agora);
                // o `enviar_ordem` usa outros nomes para o mesmo
                let apelidos = [("alvo_pts", "gain_pts"), ("trail_ativa_pts", "trail_gatilho_pts")];
                let mut campos = if let J::Obj(v) = c { v.clone() } else { vec![] };
                for (de, para) in apelidos {
                    if *c.get(para) == J::Nulo && *c.get(de) != J::Nulo {
                        campos.push((para.into(), c.get(de).clone()));
                    }
                }
                o.protecoes = protecoes(&J::Obj(campos));
                if c.get("so_alvo_stop").sim() && (o.protecoes.stop_pts.is_none() || o.protecoes.gain_pts.is_none()) {
                    return Err("so_alvo_stop exige stop_pts E gain_pts".into());
                }
                let validade = c.get("validade_min").num().unwrap_or(self.validade_min);
                let (entra, sai) = (hora_de(c, "hora_entrada", w.agora)?, hora_de(c, "hora_saida", w.agora)?);
                if let (Some(e), Some(s)) = (entra, sai) {
                    if s <= e {
                        return Err("hora_saida antes da hora_entrada: a ordem venceria antes de sair".into());
                    }
                }
                o.desde = entra.unwrap_or(0);
                o.expira = sai.unwrap_or(Ns::MAX);
                let ate = if validade > 0.0 { w.agora.max(o.desde) + (validade * MIN as f64) as Ns } else { Ns::MAX };
                o.ate = if sai.is_some() && *c.get("validade_min") == J::Nulo { o.expira } else { ate.min(o.expira) };
                let m = &w.n.mesas[a as usize];
                let tem = if m.dono == Some(Dono::Manual) { m.posicao } else { 0 };
                if p > 0.0 && o.desde <= w.agora && tem * l.sinal() < 0 && (o.qtd != tem.abs() || sai.is_some()) {
                    return Err(crate::nucleo::SO_FECHA.into());
                }
                let troca = w.n.fila[a as usize].is_some();
                let antes = w.out.len();
                w.n.pedir(w.agora, a, o, w.out, w.fatos);
                let espera = w.n.fila[a as usize].map(|f| f.espera);
                let fila = match espera {
                    Some("") if o.desde > w.agora => format!("espera as {}", c.get("hora_entrada").texto()),
                    Some("") => "a posicao contraria esta' fechando; o resto entra em seguida".into(),
                    Some(e) => e.to_string(),
                    None if w.out.len() == antes && w.n.mesas[a as usize].saindo() => "a posicao ja' esta' fechando: esta ordem conta nesse fechamento".into(),
                    None => String::new(),
                };
                Ok(obj! {"label" => a.nome(), "lado" => l.sinal(), "qtd" => o.qtd, "enviada" => w.out.len() > antes,
                         "na_fila" => espera.is_some(), "aviso" => fila, "substituiu_a_que_esperava" => troca,
                         "protecoes" => mostra(o.protecoes)})
            }
            "cancelar_ordem_manual" => {
                let a = ativo(c)?;
                let havia = w.n.fila[a as usize].take().is_some();
                let k = w.n.na_mesa(w.agora, a, w.out, w.fatos, |m, cx| m.cancelar_entradas(cx));
                Ok(obj! {"label" => a.nome(), "removido" => havia, "canceladas_no_livro" => k as i64})
            }
            "alterar_horario_ordem" => {
                let a = ativo(c)?;
                let (entra, sai) = (hora_de(c, "hora_entrada", w.agora)?, hora_de(c, "hora_saida", w.agora)?);
                let limpar = c.get("limpar").sim();
                // Valida uma copia. Um erro nao altera nem o prazo nem a ordem original.
                let mut o = w.n.fila[a as usize].ok_or("nao ha' ordem do operador esperando neste ativo")?;
                if limpar {
                    (o.desde, o.expira, o.ate) = (0, Ns::MAX, w.agora + 15 * MIN);
                }
                o.desde = entra.unwrap_or(o.desde);
                o.expira = sai.unwrap_or(o.expira);
                if entra.is_some() || sai.is_some() {
                    o.ate = if o.expira == Ns::MAX { w.agora.max(o.desde) + 15 * MIN } else { o.expira };
                }
                if o.expira <= o.desde {
                    return Err("hora_saida antes da hora_entrada".into());
                }
                w.n.fila[a as usize] = Some(o);
                Ok(obj! {"label" => a.nome()})
            }
            "rajada_manual" => {
                let a = ativo(c)?;
                if self.real && !c.get("confirmar").sim() {
                    return Err("CONTA REAL: a rajada exige confirmar=true (uma ordem de verdade por negocio)".into());
                }
                if w.n.rajada[a as usize].is_some() {
                    return Err("ja' ha' rajada neste ativo (parar_rajada_manual)".into());
                }
                let n = positivo(c, "n", None)?;
                if n > 1000 {
                    return Err("n maximo 1000 por rajada".into());
                }
                let validade = c.get("validade_min").num().filter(|x| *x > 0.0).unwrap_or(30.0);
                let j = Rajada { n, lado: lado(c)?, qtd: positivo(c, "qtd", Some(1))?, alternar: c.get("alternar").sim(),
                                 pos_max: c.get("pos_max").int().unwrap_or(0), ate: w.agora + (validade * MIN as f64) as Ns, feitas: 0, esperando: false };
                w.n.rajada[a as usize] = Some(j);
                Ok(obj! {"label" => a.nome(), "n" => n, "qtd" => j.qtd})
            }
            "parar_rajada_manual" => {
                let a = ativo(c)?;
                let j = w.n.rajada[a as usize].take();
                Ok(obj! {"label" => a.nome(), "parada" => j.is_some(), "despachadas" => j.map_or(0, |j| j.feitas)})
            }
            "fechar" => {
                let a = ativo(c)?;
                if w.n.mesas[a as usize].posicao == 0 {
                    return Err(format!("{}: nao ha' posicao aberta", a.nome()));
                }
                let lado = Lado::de(w.n.mesas[a as usize].posicao).oposto();
                // fechar com zero ou vazio e' a mercado: recusar deixaria a posicao aberta
                let v = c.get("preco_limite");
                let sem = !matches!(v, J::Bool(_)) && v.num() == Some(0.0) || matches!(v, J::Texto(x) if x.trim().is_empty());
                if let Some(p) = if sem { None } else { preco_limite(c, a, lado)? } {
                    // fechar a limite = o alvo naquele preco; o stop continua protegendo ate' la'
                    let p = Protecoes { gain_preco: Some(p), ..Default::default() };
                    w.n.na_mesa(w.agora, a, w.out, w.fatos, |m, cx| m.proteger(cx, p, cx.agora / MS));
                } else {
                    w.n.na_mesa(w.agora, a, w.out, w.fatos, |m, cx| m.sair(cx, Motivo::Operador));
                }
                Ok(obj! {"estrategia" => a.nome()})
            }
            "zerar_tudo" => {
                let com: Vec<J> = w.n.mesas.iter().filter(|m| m.posicao != 0).map(|m| m.ativo.nome().into()).collect();
                w.n.fechar_tudo(w.agora, Motivo::Operador, w.out, w.fatos);
                Ok(obj! {"estrategias_com_pos" => com})
            }
            "cancelar_ordem" => {
                w.fora.push(Externo::CancelarId(id_da_ordem(c)?));
                Ok(obj! {"aviso" => "cancelamento ENVIADO, nao confirmado: pode perder a corrida com a execucao"})
            }
            "cancelar_ordens_ativo" => {
                let a = ativo(c)?;
                w.fora.push(Externo::CancelarAtivo(a));
                Ok(obj! {"label" => a.nome(), "aviso" => "cancela TODAS as pendentes do ativo, tambem as do Profit Desktop"})
            }
            "alterar_ordem" => {
                let (preco, stop, qtd) = (c.get("preco").num(), c.get("stop_preco").num(), c.get("qtd").int());
                if preco.is_none() && stop.is_none() && qtd.is_none() {
                    return Err("informe ao menos um de preco/stop_preco/qtd".into());
                }
                if qtd.is_some_and(|q| q <= 0) {
                    return Err("qtd precisa ser maior que zero (para tirar a ordem, cancelar_ordem)".into());
                }
                w.fora.push(Externo::AlterarId { id: id_da_ordem(c)?, preco, stop, qtd });
                Ok(obj! {"aviso" => "alteracao ENVIADA, nao confirmada; aumentar a quantidade passa pelos limites, e a recusa sai no registro"})
            }

            // ------------------------------------------------------------------------------------ a posicao e a protecao
            "manual_operacao" => self.proteger(w, ativo(c)?, protecoes(c)),
            "set_stop" => self.proteger(w, ativo(c)?, Protecoes { stop_pts: valor.num(), ..Default::default() }),
            "set_alvo" => self.proteger(w, ativo(c)?, Protecoes { gain_pts: valor.num(), ..Default::default() }),
            "set_trailing" => {
                let d = valor.num();
                self.proteger(w, ativo(c)?, Protecoes { trail_dist_pts: d, trail_gatilho_pts: d, ..Default::default() })
            }
            "manual_sinal" => {
                let d = sinal(c)?;
                for k in CAMPOS {
                    if *c.get(k) != J::Nulo || matches!(c, J::Obj(v) if v.iter().any(|x| x.0 == k)) {
                        let v = c.get(k).num().filter(|x| *x != 0.0);
                        self.definir(w.n, &format!("protecao|{}|{k}", d.nome()), v.or(perm.then_some(0.0)), perm)?;
                    }
                }
                Ok(obj! {"sinal" => d.nome(), "vigente" => mostra(w.n.protecoes[d as usize]), "permanente" => perm})
            }
            "limpar_manual" => {
                let a = ativo(c)?;
                w.n.na_mesa(w.agora, a, w.out, w.fatos, |m, cx| m.limpar_protecoes(cx));
                if let Ok(d) = sinal(c) {
                    for k in CAMPOS {
                        self.definir(w.n, &format!("protecao|{}|{k}", d.nome()), None, false)?;
                    }
                }
                Ok(obj! {"label" => a.nome()})
            }
            "listar_manual" => {
                let a = ativo(c)?;
                let m = &w.n.mesas[a as usize];
                let nv = if m.posicao != 0 { m.niveis(&w.n.aj) } else { Default::default() };
                Ok(obj! {"label" => a.nome(), "pos" => m.posicao, "preco_medio" => m.medio, "preco_atual" => m.ultimo,
                         "sinal" => m.dono.map(Dono::nome), "vigente" => mostra(m.manual.p), "stop" => nv.stop, "alvo" => nv.alvo,
                         "trailing_armado" => m.manual.trail_armado || m.op.is_some_and(|o| o.armado || o.passou),
                         "piso_armado" => m.manual.piso_armado, "zeragem" => w.n.zeragem[a as usize].map(hhmm)})
            }
            "passar_ao_manual" => {
                let a = ativo(c)?;
                let m = &w.n.mesas[a as usize];
                let (pos, antes) = (m.posicao, m.dono);
                if pos == 0 {
                    return Err(format!("{}: nao ha' posicao aberta", a.nome()));
                }
                w.n.na_mesa(w.agora, a, w.out, w.fatos, |m, cx| m.passar_ao_manual(cx));
                Ok(obj! {"label" => a.nome(), "pos" => pos, "dono_anterior" => antes.map(Dono::nome),
                         "aviso" => "a posicao ficou SEM a saida do sinal: ponha a protecao com manual_operacao"})
            }
            "adotar_posicao_manual" => {
                let a = ativo(c)?;
                let m = &w.n.mesas[a as usize];
                let pos = c.get("pos").int().or(m.vista()).unwrap_or(0);
                let pm = c.get("preco_medio").num().unwrap_or(m.medio_visto);
                if pos == 0 || pm <= 0.0 {
                    return Err(format!("a corretora nao mostra posicao aberta em {} (pos={pos} pm={pm})", a.nome()));
                }
                if m.posicao != 0 && m.dono != Some(Dono::Manual) && !c.get("forcar").sim() {
                    return Err(format!("a posicao e' do sinal {}: use forcar=true so' se o dono estiver errado",
                                       m.dono.map_or("?", Dono::nome)));
                }
                w.n.na_mesa(w.agora, a, w.out, w.fatos, |m, cx| {
                    m.ajustar(cx, pos, pm);
                    m.passar_ao_manual(cx);
                });
                Ok(obj! {"label" => a.nome(), "pos" => pos, "preco_medio" => pm})
            }
            "ajustar_posicao" => {
                let a = ativo(c)?;
                let pos = valor.int().ok_or("valor invalido para posicao (inteiro)")?;
                let antes = w.n.mesas[a as usize].posicao;
                let pm = c.get("atributo").num().unwrap_or(0.0);
                w.n.na_mesa(w.agora, a, w.out, w.fatos, |m, cx| m.ajustar(cx, pos, pm));
                Ok(obj! {"estrategia" => a.nome(), "pos_antes" => antes, "pos_agora" => pos, "aviso" => "NENHUMA ordem foi enviada"})
            }

            // ------------------------------------------------------------------------------------ as travas e os limites
            "travar" | "destravar" => {
                let a = ativo(c)?;
                w.n.ativo_travado[a as usize] = acao == "travar";
                Ok(obj! {"estrategia" => a.nome()})
            }
            "travar_tudo" => {
                w.n.ativo_travado = [true; 3];
                Ok(obj! {"motivo" => valor.texto()})
            }
            "destravar_tudo" | "destravar_meta_tudo" | "destravar_perda_tudo" | "destravar_meta" | "destravar_perda" => {
                let era = w.n.trava;
                // a trava de meta e de perda e' a da conta; destravar uma nao solta a outra nem a do operador
                let alcanca = match era {
                    Some(Motivo::MetaDoDia) => !acao.contains("perda"),
                    Some(Motivo::Liquidacao) => false, // so' o destravar_tudo
                    Some(_) => !acao.contains("meta"),
                    None => true,
                };
                if acao == "destravar_tudo" {
                    w.n.destravar();
                } else if alcanca {
                    (w.n.trava, w.n.seguidas) = (None, 0);
                }
                Ok(obj! {"trava_global_desarmada" => era.is_some() && w.n.trava.is_none(),
                         "resultado_do_dia" => w.n.resultado(),
                         "aviso" => "a conta volta a travar se o nivel mudar e o resultado passar dele"})
            }
            "override_perda" => {
                let min = valor.num().unwrap_or(60.0).min(720.0);
                let ate = w.agora + (min.max(0.0) * MIN as f64) as Ns; // 0 = acaba agora
                if c.get("estrategia").texto().is_empty() {
                    (w.n.sem_perda, w.n.sem_perda_ativo) = (ate, if min > 0.0 { w.n.sem_perda_ativo } else { [ate; 3] });
                    if min > 0.0 && matches!(w.n.trava, Some(Motivo::PerdaDoDia | Motivo::Gestao)) {
                        w.n.trava = None;
                    }
                    // a perda que ja' disparou volta a valer quando a suspensao acabar; a liquidacao nunca se suspende
                    if min > 0.0 && w.n.nivel_disparado.is_some_and(|x| x < 0.0 && Some(x) != w.n.aj.nivel_liquidacao()) {
                        w.n.nivel_disparado = None;
                    }
                } else {
                    w.n.sem_perda_ativo[ativo(c)? as usize] = ate;
                }
                Ok(obj! {"override" => min > 0.0, "minutos" => min.max(0.0),
                         "aviso" => "so' as travas de PERDA; stop, alvo, zeragem e a trava do operador continuam"})
            }
            "liberar_disjuntores" => {
                let x = c.get("multiplicador").num().unwrap_or(2.0);
                if x <= 1.0 {
                    return Err("multiplicador tem que ser > 1 (2 = dobra)".into());
                }
                let mut v = vec![];
                let mut chaves: Vec<String> = ["pct_liquidacao", "perda_max_semana", "perda_max_mes", "perda_maxima_dia_global",
                    "drawdown_maximo"].map(String::from).to_vec();
                chaves.extend(Ativo::TODOS.map(|a| format!("perda_maxima_dia|{}", a.nome())));
                chaves.extend(Dono::TODOS.map(|d| format!("perda_maxima_dia|{}", d.nome())));
                for k in chaves {
                    let de = self.ler(w.n, &k)?;
                    if de > 0.0 && de.is_finite() {
                        let para = if k == "pct_liquidacao" { (de * x).min(1.0) } else { de * x };
                        self.definir(w.n, &k, Some(para), false)?;
                        v.push(obj! {"ajuste" => k, "de" => de, "para" => para});
                    }
                }
                if w.n.trava != Some(Motivo::Liquidacao) {
                    w.n.trava = None;
                }
                w.n.seguidas = 0;
                Ok(obj! {"multiplicador" => x, "ajustes" => v, "aviso" => "so' SESSAO"})
            }
            "checar_limites" => {
                let a = ativo(c)?;
                let q = positivo(c, "qtd", Some(1))?;
                let l = if *c.get("lado") == J::Nulo { Lado::Compra } else { lado(c)? };
                let m = &w.n.mesas[a as usize];
                if m.posicao != 0 && Lado::de(m.posicao) != l && q <= m.posicao.abs() {
                    return Ok(obj! {"bloqueios" => vec![], "itens" => vec![obj! {"limite" => "reducao", "ok" => true}]});
                }
                let v = w.n.limites(w.agora, Dono::Manual, a, q);
                let itens: Vec<J> = v.iter().map(|x| if x.1 { obj! {"limite" => x.0, "ok" => true} }
                                                 else { obj! {"limite" => x.0, "ok" => false, "detalhe" => x.2} }).collect();
                let ruins: Vec<J> = v.iter().filter(|x| !x.1).map(|x| x.0.into()).collect();
                Ok(obj! {"ok" => ruins.is_empty(), "bloqueios" => ruins, "itens" => itens, "resultado_do_dia" => w.n.resultado()})
            }
            "set_risco_ordens" => {
                let nome = c.get("atributo").texto();
                if !Ajustes::NOMES.contains(&nome) {
                    return Err(match sem_objeto(nome) {
                        Some(porque) => format!("'{nome}' nao existe no RTrader: {porque}"),
                        None => format!("atributo '{nome}' desconhecido - use um de: {}", Ajustes::NOMES.join(", ")),
                    });
                }
                let chave = if Ajustes::POR_ATIVO.contains(&nome) { format!("{nome}|{}", exige_ativo(c, nome)?.nome()) } else { nome.into() };
                self.ajustar(w, c, chave, valor_ou_padrao(valor)?, perm)
            }
            "set_risco_sinal" | "remover_risco_sinal_sessao" => {
                let tipo = c.get("tipo").texto();
                if !matches!(tipo, "perda_maxima_dia" | "meta_ganho_dia") {
                    return Err("'tipo' precisa ser 'perda_maxima_dia' ou 'meta_ganho_dia'".into());
                }
                let chave = format!("{tipo}|{}", sinal(c)?.nome());
                if acao == "set_risco_sinal" {
                    let v = valor.num().filter(|v| *v > 0.0).ok_or("valor tem que ser > 0 (em R$)")?;
                    self.ajustar(w, c, chave, Some(v), perm)
                } else {
                    self.ajustar(w, c, chave, None, false)
                }
            }
            "set_meta" => {
                // zero ou negativo = sem meta
                let v = valor.num().ok_or("valor invalido")?;
                let v = if v > 0.0 { v } else { f64::MAX };
                let chave = format!("meta_ganho_dia|{}", ativo(c)?.nome());
                self.ajustar(w, c, chave, Some(v), perm)
            }
            "set_gestao" | "set_param" | "set_global" => self.ajuste_antigo(w, c, perm),

            // ------------------------------------------------------------------------------------ a quantidade e os parametros
            "set_qtd_sinal" => {
                let x = c.get("multiplicador").num().filter(|x| *x > 0.0).ok_or("'multiplicador' tem que ser > 0")?;
                self.quantidade(w, c, Some(x), perm)
            }
            "remover_qtd_sinal_sessao" => self.quantidade(w, c, None, false),
            "set_lote" => {
                if ativo(c)? != Ativo::Win {
                    return Err("no WDO e no BIT a ordem do operador diz a propria quantidade".into());
                }
                let q = valor.int().filter(|q| *q >= 1).ok_or("lote minimo e' 1")?;
                self.todas_as_quantidades(w, c, Some(q as f64), perm)
            }
            "definir_parametro_agente" => {
                let (chave, v) = parametro(c.get("nome").texto(), valor)?;
                // no motor atual este comando e' permanente, a menos que se diga que nao
                let perm = *c.get("permanente") == J::Nulo || perm;
                self.ajustar(w, c, chave, Some(v), perm)
            }
            "remover_parametro_sessao" => {
                let (chave, _) = parametro(c.get("nome").texto(), &J::Num(1.0))?;
                let havia = self.tabela.get(&chave).is_some_and(|k| k.sessao.is_some());
                self.definir(w.n, &chave, None, false)?;
                Ok(obj! {"ok" => havia, "nome" => c.get("nome").texto(), "removeu" => havia})
            }
            "listar_parametros_sessao" => Ok(obj! {"parametros" => self.listar(|k| k.sessao)}),
            "listar_overrides_permanentes" => Ok(obj! {"overrides" => self.listar(|k| k.permanente)}),
            "listar_regras_alteradas" => {
                let v: Vec<J> = self.tabela.iter().filter(|x| x.1.vale() != x.1.padrao)
                    .map(|(k, x)| obj! {"regra" => k.as_str(), "padrao" => x.padrao, "atual" => x.vale()}).collect();
                Ok(obj! {"total_alteradas" => v.len() as i64, "alteradas" => v})
            }
            "remover_override_permanente" => {
                let k = c.get("chave").texto();
                let havia = self.tabela.get(k).is_some_and(|x| x.permanente.is_some());
                if havia {
                    let agora = self.tabela[k].vale();
                    self.definir(w.n, k, None, true)?;
                    self.definir(w.n, k, Some(agora), false)?; // o valor vivo nao muda; na proxima subida volta o padrao
                }
                Ok(obj! {"ok" => havia, "chave" => k})
            }
            "restaurar_regras_dia" => {
                let chaves: Vec<String> = self.tabela.iter().filter(|x| x.1.sessao.is_some()).map(|x| x.0.clone()).collect();
                for k in &chaves {
                    self.definir(w.n, k, None, false)?;
                }
                Ok(obj! {"quantidade" => chaves.len() as i64, "restauradas" => chaves.into_iter().map(J::from).collect::<Vec<_>>()})
            }

            // ------------------------------------------------------------------------------------ a conta e o motor
            "encerrar_motor" | "trocar_conta" => {
                let espera = w.n.depois.is_some();
                if c.get("cancelar").sim() {
                    if w.n.depois.as_ref().is_some_and(|d| d.indo) {
                        return Err("tarde demais: ja' esta' acontecendo".into());
                    }
                    w.n.depois = None;
                    return Ok(obj! {"havia" => espera});
                }
                if espera {
                    return Err("ja' ha' um encerramento ou uma troca de conta em curso (cancelar=true desiste)".into());
                }
                let confirmado = c.get("confirmar").sim();
                let motivo = c.get("motivo").texto().to_string();
                if acao == "encerrar_motor" {
                    if self.real && !confirmado {
                        return Err("conta real: mande confirmar=true".into());
                    }
                    // a swing atravessa a noite: o encerramento nunca a fecha
                    let zera = !matches!(c.get("zerar"), J::Bool(false)) && self.modo != Modalidade::Swing;
                    let aberta = w.n.mesas.iter().any(|m| m.posicao != 0);
                    if zera {
                        w.n.fechar_tudo(w.agora, Motivo::Operador, w.out, w.fatos);
                    }
                    w.n.depois = Some(Depois { codigo: 0, conta: None, motivo, com_posicao: !zera, ate: w.agora + 60 * S, indo: false });
                    if !zera {
                        self.sair_ja(w); // as pernas ficam na corretora, protegendo
                    }
                    return Ok(obj! {"fecha_as_posicoes" => zera && aberta, "aviso" => if zera && aberta {
                        "fechando; o motor encerra quando a corretora confirmar (se nao confirmar em 60 s, ele segue no ar)" } else { "" }});
                }
                let nome = ["conta", "valor", "destino"].iter().map(|k| c.get(k).texto()).find(|s| !s.is_empty()).unwrap_or("");
                let para = Modalidade::de(nome).ok_or("diga a conta: simulador, real ou swing")?;
                if para == self.modo {
                    return Err(format!("a conta ja' e' a {}", para.nome()));
                }
                if para.dinheiro() && !confirmado {
                    return Err("conta com dinheiro: mande confirmar=true".into());
                }
                let ao_fechar = c.get("ao_fechar").sim();
                if !ao_fechar && !w.n.quieto(false) {
                    return Err("ha' ordem viva ou esperando: cancele antes, ou use ao_fechar=true".into());
                }
                let ate = w.agora + (c.get("validade_min").num().unwrap_or(120.0) * 60.0) as i64 * S;
                w.n.depois = Some(Depois { codigo: if c.get("reiniciar").sim() { OUTRA_CONTA } else { TROCAR }, conta: Some(para.nome().into()), motivo,
                                           com_posicao: !ao_fechar, ate, indo: false });
                let ja = w.n.quieto(ao_fechar);
                Ok(obj! {"conta" => para.nome(), "aviso" => if ja { "trocando agora" } else { "nada mais abre; troca quando a posicao fechar" }})
            }
            "diagnostico_memoria" => Ok(obj! {"ordens_guardadas" => w.n.mesas.iter().map(|m| m.ordens().len() as i64).sum::<i64>()}),
            _ => Err(match sem_objeto(acao) {
                Some(porque) => format!("'{acao}' nao existe no RTrader: {porque}"),
                None => format!("Acao desconhecida: '{acao}'"),
            }),
        }
    }

    fn sair_ja(&mut self, w: &mut Mundo) {
        if let Some(d) = w.n.depois.as_mut() {
            d.indo = true;
            w.fora.push(Externo::Encerrar { codigo: d.codigo, motivo: d.motivo.clone(), conta: d.conta.clone() });
        }
    }

    /// O encerramento ou a troca de conta que esperava as ordens: chegou a hora?
    pub fn quando_der(&mut self, w: &mut Mundo) {
        let Some(d) = w.n.depois.as_ref().filter(|d| !d.indo) else { return };
        if w.n.quieto(!d.com_posicao) {
            self.sair_ja(w);
        } else if w.agora > d.ate {
            w.n.depois = None;
            w.fatos.push(Fato::Aviso { ativo: Ativo::Win, texto: "*** o encerramento ou a troca de conta desistiu: ainda ha' posicao ou ordem ***" });
        }
    }

    /// O que se ajustou nos sinais vale em qualquer conta; o risco e' de cada uma.
    pub fn sinais_de(&mut self, n: &mut Nucleo, velho: &Comandos) {
        for (k, x) in &velho.tabela {
            let do_sinal = ["sinal_ligado|", "hora_ini|", "hora_fim|", "qtd|", "protecao|"].iter().any(|p| k.starts_with(p));
            if let (true, Some(v)) = (do_sinal, x.sessao) {
                let _ = self.definir(n, k, Some(v), false);
            }
        }
    }

    /// A quantidade de um sinal, ou de todos ("todos" ou sem nome).
    fn quantidade(&mut self, w: &mut Mundo, c: &J, x: Option<f64>, perm: bool) -> R {
        if matches!(c.get("sinal").texto().to_lowercase().as_str(), "todos" | "") {
            return self.todas_as_quantidades(w, c, x, perm);
        }
        let d = sinal(c)?;
        if !d.sinal() {
            return Err("a ordem do operador diz a propria quantidade".into());
        }
        self.ajustar(w, c, format!("qtd|{}", d.nome()), x, perm)
    }
    fn todas_as_quantidades(&mut self, w: &mut Mundo, c: &J, x: Option<f64>, perm: bool) -> R {
        let mut r = Err("nao ha' sinal no motor, e a ordem do operador diz a propria quantidade".into());
        for d in Dono::SINAIS {
            r = self.ajustar(w, c, format!("qtd|{}", d.nome()), x, perm);
            r.as_ref().map_err(String::clone)?;
        }
        r
    }

    fn proteger(&mut self, w: &mut Mundo, a: Ativo, p: Protecoes) -> R {
        if p.vazia() {
            return Err(format!("informe ao menos um de: {}", CAMPOS.join(", ")));
        }
        let m = &w.n.mesas[a as usize];
        if m.posicao == 0 {
            return Err(format!("{}: nao ha' posicao aberta (para as proximas operacoes, manual_sinal)", a.nome()));
        }
        let d = m.dono;
        w.n.na_mesa(w.agora, a, w.out, w.fatos, |m, cx| m.proteger(cx, p, cx.agora / MS));
        Ok(obj! {"label" => a.nome(), "aplicados" => mostra(p), "vigente" => mostra(w.n.mesas[a as usize].manual.p),
                 "sinal_da_posicao" => d.map(Dono::nome)})
    }

    /// Os nomes antigos de ajuste (`set_gestao`, `set_param`, `set_global`) que ainda tem objeto aqui.
    fn ajuste_antigo(&mut self, w: &mut Mundo, c: &J, perm: bool) -> R {
        let nome = c.get("atributo").texto();
        let valor = c.get("valor");
        let v = valor_ou_padrao(valor)?;
        let alvo = |t: &str| Ok::<_, String>(format!("{t}|{}", exige_ativo(c, nome)?.nome()));
        let chave = match nome.to_lowercase().as_str() {
            "perda_maxima_dia" => alvo("perda_maxima_dia")?,
            "meta_ganho_dia" => alvo("meta_ganho_dia")?,
            "lote" => return self.todas_as_quantidades(w, c, v, perm),
            "max_ordens_minuto_global" => "max_ordens_minuto".into(),
            "ganho_total_conta" => {
                let v = v.map(|v| v * (1.0 - w.n.aj.ir_pct) / w.n.aj.capital_alocado.max(1.0));
                return self.ajustar(w, c, "meta_liquida_pct".into(), v, perm);
            }
            n if Ajustes::NOMES.contains(&n) && !Ajustes::POR_ATIVO.contains(&n) => n.into(),
            n if Ajustes::NOMES.contains(&n) => alvo(n)?,
            _ => return Err(format!("'{nome}' nao existe no RTrader")),
        };
        self.ajustar(w, c, chave, v, perm)
    }

    fn listar(&self, f: impl Fn(&Camadas) -> Option<f64>) -> Vec<J> {
        self.tabela.iter().filter_map(|(k, x)| f(x).map(|v| obj! {"chave" => k.as_str(), "valor" => v, "padrao" => x.padrao})).collect()
    }
}

fn numero(s: &str) -> Option<f64> {
    s.trim().parse().ok()
}
fn valor_ou_padrao(v: &J) -> Result<Option<f64>, String> {
    if *v == J::Nulo || matches!(v.texto().to_lowercase().as_str(), "padrao" | "padrão" | "default") {
        return Ok(None);
    }
    v.num().map(Some).ok_or_else(|| format!("valor '{v}' invalido"))
}
fn exige_ativo(c: &J, nome: &str) -> Result<Ativo, String> {
    if ["ativo", "estrategia", "label"].iter().all(|k| c.get(k).texto().is_empty()) {
        return Err(format!("'{nome}' exige o campo 'ativo' (WIN, WDO ou BIT)"));
    }
    ativo(c)
}
fn id_da_ordem(c: &J) -> Result<String, String> {
    let j = c.get("order_id");
    let s = j.int().map_or_else(|| j.texto().to_string(), |x| x.to_string());
    if s.is_empty() { Err("order_id obrigatorio".into()) } else { Ok(s) }
}

/// Os nomes de parametro que os comandos do MCP montam (`sinal_ligado_<sinal>`, `zeragem_hora_win`, `<sinal>_hora_ini`...).
fn parametro(nome: &str, valor: &J) -> Result<(String, f64), String> {
    let nome = nome.trim().to_lowercase();
    let ruim = || format!("o parametro '{nome}' nao existe no RTrader");
    let num = || valor.num().ok_or_else(|| format!("valor '{valor}' invalido para {nome}"));
    let seg = || hora(valor.texto()).or(valor.int()).ok_or_else(|| format!("hora '{valor}' invalida: use HH:MM"));
    if let Some(d) = nome.strip_prefix("sinal_ligado_").and_then(dono) {
        return Ok((format!("sinal_ligado|{}", d.nome()), f64::from(valor.sim())));
    }
    if let Some(a) = nome.strip_prefix("zeragem_ligada_").and_then(Ativo::de) {
        // ligar de novo = a hora padrao do ativo
        let padrao = [18 * 3600 + 600, 18 * 3600 + 600, 19 * 3600 + 3000][a as usize] as f64;
        return Ok((format!("zeragem|{}", a.nome()), if valor.sim() { padrao } else { -1.0 }));
    }
    if let Some(a) = nome.strip_prefix("zeragem_hora_").and_then(Ativo::de) {
        return Ok((format!("zeragem|{}", a.nome()), seg()? as f64));
    }
    if nome == "ordem_validade_min" || Ajustes::NOMES.contains(&nome.as_str()) && !Ajustes::POR_ATIVO.contains(&nome.as_str()) {
        return Ok((nome.clone(), num()?));
    }
    let (d, resto) = nome.split_once('_').ok_or_else(ruim)?;
    let d = dono(d).ok_or_else(ruim)?.nome();
    match resto {
        "hora_ini" | "hora_fim" => Ok((format!("{resto}|{d}"), seg()? as f64)),
        "qtd_multiplicador" => Ok((format!("qtd|{d}"), num()?)),
        "perda_maxima_dia" | "meta_ganho_dia" => Ok((format!("{resto}|{d}"), num()?)),
        r => match r.strip_prefix("manual_").filter(|k| CAMPOS.contains(k)) {
            Some(k) => Ok((format!("protecao|{d}|{k}"), num()?)),
            None => Err(ruim()),
        },
    }
}

/// O que ficou de fora desta versao, e por que. Responde claro em vez de "desconhecido".
fn sem_objeto(nome: &str) -> Option<&'static str> {
    Some(match nome {
        "r2_dobra_no_dreno" | "r2_entrada_no_dreno" | "r3_pernas_nativas" | "r4_saida_nativa" | "receptor" =>
            "o motor inteiro ja' e' em Rust, nao ha' o que ligar",
        "colar_fechamento_reais" => "a saida cancela as pernas e sai a mercado, nao ha' ordem de fechamento parada para colar",
        "envio_incerto_max_s" => "a ordem calada e' consultada a cada 2 s e resolvida pela posicao em 10 s",
        "adocao_pelo_aviso" => "a execucao de fora entra na conta na hora, sempre",
        "alavancagem_acoes" | "swing_teto_descoberto_opcao" | "swing_pct_posicao_max" | "swing_stop_corretora"
        | "operar_ticker_swing" | "ativo_operacao" | "assinar_ticker" => "o RTrader opera so' WIN, WDO e BIT",
        "estudar_opcoes" | "estudar_whale_opcoes" => "o estudo de opcoes nao faz parte do motor",
        "ensinar_agente" | "ensinar_agente_com_evidencia" | "perguntar_agente" | "aprovar_proposta_agente"
        | "rejeitar_proposta_agente" | "revogar_decisao_ia_agente" | "marcar_diretiva_implementada_agente"
        | "promover_pleno_orcamento_agente" => "o RTrader nao tem a IA do agente",
        "limite_financeiro_ordem" | "limite_exposicao_capital_total" => "so' valia para acoes; no futuro contam os contratos e a margem",
        "fonte_opcional" => "o RTrader so' usa a corretora",
        "alerta_externo_ligado" => "o RTrader nao manda nada para fora desta maquina: os alertas estao no registro",
        _ => return None,
    })
}

/// Ha' quanto tempo o dia comecou, para quem monta a resposta (HH:MM:SS).
pub fn agora_em_texto(agora: Ns) -> String {
    let s = segundo_do_dia(agora / MS);
    format!("{}:{:02}", hhmm(s), s % 60)
}
