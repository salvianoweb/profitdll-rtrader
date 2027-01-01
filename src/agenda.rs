//! O que tem hora marcada: os comandos (`agendar_comando`) e as ordens para a abertura (`agendar_ordem_abertura`). O MCP so'
//! grava os pedidos em dois arquivos; quem os cumpre e' o motor, pelas mesmas regras de sempre:
//! - um agendamento executa no maximo uma vez por dia, e a marca vai ao disco ANTES: uma queda no meio nunca repete ordem;
//! - sem condicao, a tolerancia e' de 2 min; o motor fora na hora = perdido, nunca atrasado;
//! - com condicao, a janela vai de `hora` a `ate`; passou sem as condicoes = expirado.

use crate::json::J;
use crate::mesa::Ns;
use crate::obj;
use crate::pasta::gravar;
use crate::registro::ESTRATEGIA;
use crate::relogio::{aaaammdd, dia_de, hms, hora, segundo_do_dia};
use crate::tipos::{Ativo, N_ATIVOS};
use crate::vigia::cedo;
use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

const TOLERANCIA_S: i64 = 120;
/// o registro de hoje, lido do fim: o arquivo inteiro tem dezenas de MB
const LER_NO_MAXIMO: u64 = 30_000_000;
const DA_ORDEM: [&str; 7] = ["stop_pts", "gain_pts", "piso_ganho_reais", "trail_gatilho_pts", "trail_dist_pts", "preco_limite", "so_alvo_stop"];

/// O que a agenda precisa do motor.
pub trait Motor {
    /// um pedido como os do MCP
    fn atender(&mut self, pedido: J) -> J;
    /// de cada ativo: a posicao, e se da' para negociar agora (fora do leilao, com negocio fresco)
    fn ativos(&mut self) -> Option<[(i64, bool); N_ATIVOS]>;
    /// o mesmo retrato do get_state
    fn retrato(&mut self) -> J;
    fn diz(&mut self, ev: &'static str, obs: String);
}

/// Um arquivo que outro programa grava: so' se le de novo quando muda.
struct Espelho {
    arq: PathBuf,
    mudou: Option<SystemTime>,
    j: J,
}

impl Espelho {
    fn novo(arq: PathBuf) -> Espelho {
        Espelho { arq, mudou: None, j: J::Nulo }
    }
    /// Ilegivel (o MCP pode estar no meio da escrita) = fica o que estava, e tenta de novo na proxima.
    fn olhar(&mut self) -> &J {
        let em = std::fs::metadata(&self.arq).and_then(|m| m.modified()).ok();
        if em.is_none() {
            (self.mudou, self.j) = (None, J::Nulo);
        } else if em != self.mudou {
            if let Some(j) = ler(&self.arq) {
                (self.mudou, self.j) = (em, j);
            }
        }
        &self.j
    }
}

fn ler(arq: &Path) -> Option<J> {
    let t = std::fs::read(arq).ok()?;
    J::ler(String::from_utf8_lossy(&t).trim_start_matches('\u{feff}')).ok()
}

/// Ausencia = primeira execucao. Erro de leitura ou formato nao e' uma agenda vazia.
fn ler_marcas(arq: &Path) -> std::io::Result<BTreeMap<String, J>> {
    let texto = match std::fs::read_to_string(arq) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        t => t?,
    };
    let invalido = || std::io::Error::new(std::io::ErrorKind::InvalidData, "esperava um objeto execucoes");
    let J::Obj(campos) = J::ler(texto.trim_start_matches('\u{feff}')).map_err(|_| invalido())? else {
        return Err(invalido());
    };
    let mut marcas = campos.into_iter().filter(|(k, _)| k == "execucoes");
    match (marcas.next(), marcas.next()) {
        (Some((_, J::Obj(v))), None) => Ok(v.into_iter().collect()),
        _ => Err(invalido()),
    }
}

pub struct Agenda {
    comandos: Espelho,
    ordens: Espelho,
    arq_feitos: PathBuf,
    /// "id@dia" -> o que aconteceu; so' o motor grava este arquivo
    feitos: Option<BTreeMap<String, J>>,
    /// o motivo da espera ja' dito: so' se diz de novo quando muda
    espera: BTreeMap<String, String>,
    /// as ordens da abertura que ESTE processo pos na fila
    na_fila: BTreeSet<String>,
    diario: Diario,
}

impl Agenda {
    pub fn nova(pasta: &Path) -> Agenda {
        Agenda { comandos: Espelho::novo(pasta.join("agendamentos_mcp.json")), ordens: Espelho::novo(pasta.join("ordens_manuais_agendadas.json")),
                 arq_feitos: pasta.join("agendamentos_mcp_execucoes.json"), feitos: None, espera: BTreeMap::new(), na_fila: BTreeSet::new(),
                 diario: Diario { arq: pasta.join("robo_multi_log.csv"), ..Diario::default() } }
    }

    /// Cumpre o que esta' na hora. Devolve se ha' alguem esperando uma condicao (e ai' vale olhar mais vezes por segundo).
    pub fn passo(&mut self, t: Ns, m: &mut dyn Motor) -> bool {
        self.abertura(t, m);
        let (s, dia) = (segundo_do_dia(t / 1_000_000), dia_de(t / 1_000_000));
        let hoje = data(dia);
        // 1/1/1970 foi quinta
        let util = (dia + 3).rem_euclid(7) < 5;
        let da_hora: Vec<(J, bool)> = self.comandos.olhar().get("agendamentos").lista().iter().filter_map(|e| {
            let vale = *e.get("ativo") == J::Nulo || e.get("ativo").sim();
            let do_dia = if e.get("recorrencia").texto() == "uma_vez" { e.get("data").texto() == hoje } else { util };
            let de = hora(e.get("hora").texto()).filter(|de| vale && do_dia && s >= *de)?;
            let ate = hora(e.get("ate").texto()).unwrap_or(de + TOLERANCIA_S);
            Some((e.clone(), s > ate))
        }).collect();
        if da_hora.is_empty() {
            return false;
        }
        if self.feitos.is_none() {
            match ler_marcas(&self.arq_feitos) {
                Ok(v) => self.feitos = Some(v),
                Err(e) => {
                    if self.espera.insert("marcas".into(), String::new()).is_none() {
                        m.diz("AGENDAMENTO_ERRO", format!("nao li {}: {e}; comandos agendados suspensos", self.arq_feitos.display()));
                    }
                    return true;
                }
            }
        }
        let mut armado = false;
        for (e, tarde) in da_hora {
            // A marca da primeira ocorrencia ja' vale para o resto deste mesmo lote.
            if !self.feitos.as_ref().is_some_and(|f| f.contains_key(&chave(&e, &hoje))) {
                armado |= self.um(t, &hoje, &e, tarde, m);
            }
        }
        armado
    }

    /// Um agendamento na janela (ou ja' fora dela). Devolve se ele continua esperando.
    fn um(&mut self, t: Ns, hoje: &str, e: &J, tarde: bool, m: &mut dyn Motor) -> bool {
        let k = chave(e, hoje);
        let quem = format!("{} {} {}", e.get("id").texto(), e.get("ferramenta").texto(), e.get("hora").texto());
        let condicoes = if let J::Obj(v) = e.get("condicoes") { v.as_slice() } else { &[] };
        if tarde {
            let (st, ev, obs) = if condicoes.is_empty() {
                ("perdido", "AGENDAMENTO_PERDIDO", "o motor nao estava no ar na hora; nao executa atrasado".to_string())
            } else {
                let esperava = self.espera.get(&k).map_or("o motor estava fora na janela?", |x| x);
                ("expirado", "AGENDAMENTO_EXPIRADO", format!("a janela acabou sem as condicoes; NAO executado (esperava: {esperava})"))
            };
            m.diz(ev, format!("{quem} - {obs}"));
            self.marcar(t, e, &k, st, &obs, m);
            return false;
        }
        for (cond, alvo) in condicoes {
            let alvo = if let J::Texto(x) = alvo { x.clone() } else { alvo.to_string() };
            if let Err(falta) = self.vale(hoje, cond, &alvo, m) {
                let falta = format!("{cond}={alvo}: {falta}");
                if self.espera.get(&k) != Some(&falta) {
                    m.diz("AGENDAMENTO_AGUARDANDO", format!("{quem}: {falta}"));
                    self.espera.insert(k, falta);
                }
                return true;
            }
        }
        // a marca primeiro: sem ela no disco, uma queda no meio repetiria a ordem
        if !self.marcar(t, e, &k, "executando", "", m) {
            return false;
        }
        let r = m.atender(obj! {"id" => format!("agendado {}", e.get("id").texto()), "comandos" => e.get("comandos").clone()});
        let v = r.get("resultados").lista();
        let falhou = v.is_empty() || v.iter().any(|x| *x.get("ok") == J::Bool(false) || !x.get("erro").texto().is_empty());
        let resumo: String = if v.is_empty() { r.to_string() } else { J::Lista(v.to_vec()).to_string() }.chars().take(400).collect();
        self.marcar(t, e, &k, if falhou { "erro" } else { "ok" }, &resumo, m);
        m.diz("AGENDAMENTO_EXECUTADO", format!("{quem} -> {}: {resumo}", if falhou { "ERRO" } else { "ok" }));
        false
    }

    /// Guarda o que aconteceu, na memoria e no disco. `false` = o disco recusou.
    fn marcar(&mut self, t: Ns, e: &J, k: &str, st: &str, resumo: &str, m: &mut dyn Motor) -> bool {
        let feitos = self.feitos.get_or_insert_with(BTreeMap::new);
        feitos.insert(k.into(), obj! {"status" => st, "quando" => quando(t), "ferramenta" => e.get("ferramenta").texto(), "resumo" => resumo});
        let j = obj! {"execucoes" => J::Obj(feitos.iter().map(|(k, v)| (k.clone(), v.clone())).collect())};
        gravar(&self.arq_feitos, &j.to_string()).map_err(|x| m.diz("AGENDAMENTO_ERRO", format!("{k}: a marca '{st}' nao foi ao disco: {x}"))).is_ok()
    }

    /// Uma condicao vale agora? O que falta sai sem numero que muda a cada segundo: so' se diz de novo quando muda.
    fn vale(&mut self, hoje: &str, cond: &str, alvo: &str, m: &mut dyn Motor) -> Result<(), String> {
        let falta = |sim: bool, x: &str| if sim { Ok(()) } else { Err(x.to_string()) };
        match cond {
            "negociavel" | "com_posicao" | "sem_posicao" => {
                let a = Ativo::de(alvo).ok_or("este ativo nao e' do RTrader")?;
                let (pos, negocia) = m.ativos().ok_or("o motor nao respondeu")?[a as usize];
                match cond {
                    "negociavel" => falta(negocia, "leilao, fora do horario ou sem negocio fresco"),
                    "com_posicao" => falta(pos != 0, "sem posicao"),
                    _ => falta(pos == 0, "com posicao aberta"),
                }
            }
            "depois_de" => match self.feitos.as_ref().and_then(|f| f.get(&format!("{alvo}@{hoje}"))).map(|x| x.get("status").texto()) {
                Some("ok") => Ok(()),
                None | Some("executando") => Err("ainda nao executou hoje".into()),
                Some(st) => Err(format!("terminou '{st}' hoje: este nao segue")),
            },
            "evento" => {
                let (nome, texto) = alvo.split_once('~').unwrap_or((alvo, ""));
                falta(self.diario.houve(hoje, &nome.trim().to_uppercase(), texto.trim()), "ainda nao aconteceu hoje")
            }
            "estado" => {
                let r = m.retrato();
                alvo.split(';').map(str::trim).filter(|x| !x.is_empty()).try_for_each(|x| {
                    let (campo, op, valor) = partes(x).ok_or(format!("'{x}' invalido: use 'campo op valor'"))?;
                    let atual = no_retrato(&r, campo).ok_or(format!("o campo '{campo}' nao existe no estado do motor"))?;
                    falta(compara(atual, op, valor), &format!("ainda nao: {x}"))
                })
            }
            _ => Err("condicao desconhecida".into()),
        }
    }

    // -------------------------------------------------------------------------------------------- as ordens da abertura
    /// Vao para a fila do `manual` a partir das 08:57 (antes disso o motor ainda pode subir de novo) e saem no 1o negocio.
    fn abertura(&mut self, t: Ns, m: &mut dyn Motor) {
        let (s, hoje) = (segundo_do_dia(t / 1_000_000), data(dia_de(t / 1_000_000)));
        let J::Lista(mut v) = self.ordens.olhar().get("ordens").clone() else { return };
        if cedo(t) {
            return;
        }
        let (mut ditos, mut pedidos) = (vec![], vec![]);
        let mut vistos = BTreeSet::new();
        for o in &mut v {
            let (id, st, dia) = (o.get("id").texto().to_string(), o.get("status").texto().to_string(), o.get("dia").texto().to_string());
            let na_fila = st == "enfileirada";
            if !(na_fila && dia == hoje || st == "agendada" && dia <= hoje) {
                continue;
            }
            let tarde = s >= hora(o.get("ate").texto()).unwrap_or(9 * 3600 + 900);
            let (novo, obs) = if na_fila && self.diario.saiu(&hoje, &id, Ativo::de(o.get("label").texto())) {
                ("enviada", "saiu")
            } else if dia < hoje {
                ("vencida", "o dia passou sem o motor no ar")
            } else if tarde {
                ("perdida", if na_fila { "a hora passou e ela nao saiu" } else { "o motor subiu depois da hora" })
            } else if self.na_fila.contains(&id) || !vistos.insert(id.clone()) {
                continue;
            } else {
                let mut c = vec![("acao".to_string(), J::from("ordem_manual")), ("motivo".into(), format!("agendada:{id}").into()),
                                 ("hora_saida".into(), o.get("ate").clone())];
                c.extend(["label", "lado", "qtd"].iter().chain(&DA_ORDEM).filter(|k| *o.get(k) != J::Nulo).map(|k| (k.to_string(), o.get(k).clone())));
                pedidos.push((id.clone(), J::Obj(c)));
                por(o, "enfileirada_em", quando(t).into());
                ("enfileirada", "sai no 1o negocio da abertura")
            };
            por(o, "status", novo.into());
            ditos.push(format!("{id} {} lado {} qtd {} ate {}: {novo} - {obs}", o.get("label").texto(), o.get("lado"), o.get("qtd"), o.get("ate").texto()));
        }
        if ditos.is_empty() {
            return;
        }
        // a marca primeiro, como nos comandos
        if let Err(e) = gravar(&self.ordens.arq, &obj! {"ordens" => v}.to_string()) {
            return m.diz("AGENDAMENTO_ERRO", format!("a marca das ordens da abertura nao foi ao disco: {e}; nada foi pedido"));
        }
        for x in ditos {
            m.diz("ORDEM_AGENDADA", x);
        }
        for (id, c) in pedidos {
            self.na_fila.insert(id.clone());
            let r = m.atender(obj! {"id" => format!("agendada {id}"), "comandos" => vec![c]});
            if !r.get("resultados").lista().iter().any(|x| x.get("ok").sim()) {
                m.diz("ORDEM_AGENDADA", format!("{id}: *** recusada *** {r}"));
            }
        }
    }
}

// ------------------------------------------------------------------------------------------------ o registro de hoje
/// Uma linha do registro: o numero dela, de quem e' e o texto, em minusculas.
type Linha = (usize, String, String);

/// O que o motor registrou hoje, por evento: so' se le o que chegou depois da ultima vez.
#[derive(Default)]
struct Diario {
    arq: PathBuf,
    lido: Option<u64>,
    n: usize,
    eventos: BTreeMap<String, Vec<Linha>>,
}

impl Diario {
    fn por_em_dia(&mut self, hoje: &str) -> std::io::Result<()> {
        let mut f = std::fs::File::open(&self.arq)?;
        let tamanho = f.metadata()?.len();
        let de = self.lido.unwrap_or(tamanho.saturating_sub(LER_NO_MAXIMO));
        if tamanho <= de {
            return Ok(());
        }
        f.seek(SeekFrom::Start(de))?;
        let mut b = Vec::new();
        f.take(tamanho - de).read_to_end(&mut b)?;
        // a ultima linha pode estar no meio da escrita: fica para a proxima
        let Some(fim) = b.iter().rposition(|c| *c == b'\n') else { return Ok(()) };
        self.lido = Some(de + fim as u64 + 1);
        for l in String::from_utf8_lossy(&b[..fim]).lines().filter(|l| l.starts_with(hoje)) {
            let p: Vec<&str> = l.splitn(9, ',').collect();
            if p.len() > 2 {
                self.n += 1;
                self.eventos.entry(p[2].into()).or_default().push((self.n, p[1].into(), p.get(8).unwrap_or(&"").to_lowercase()));
            }
        }
        Ok(())
    }
    fn de(&mut self, hoje: &str, evento: &str) -> &[Linha] {
        let _ = self.por_em_dia(hoje);
        self.eventos.get(evento).map_or(&[], Vec::as_slice)
    }
    /// Pelo nome daqui ou pelo do motor antigo, que e' o que o MCP ensina.
    fn houve(&mut self, hoje: &str, evento: &str, texto: &str) -> bool {
        let evento = match evento {
            "INSCRICAO_BOOT_FIM" => "ASSINADOS",
            "TROCA_CONTA_AO_VIVO" => "TROCA_DE_CONTA",
            x => x,
        };
        let texto = texto.to_lowercase();
        self.de(hoje, evento).iter().any(|l| l.2.contains(&texto))
    }
    /// Depois do pedido da ordem agendada `id` alguma ordem do ativo foi a' corretora? Na duvida, saiu: nunca vai duas vezes.
    fn saiu(&mut self, hoje: &str, id: &str, a: Option<Ativo>) -> bool {
        let marca = format!("agendada:{id}");
        let Some(pediu) = self.de(hoje, "COMANDO_MCP").iter().find(|l| l.2.contains(&marca)).map(|l| l.0) else { return false };
        self.de(hoje, "ORDEM_ENVIADA").iter().any(|l| l.0 > pediu && a.is_none_or(|a| l.1 == ESTRATEGIA[a as usize]))
            || self.de(hoje, "ENVIO_PRESO").iter().any(|l| l.0 > pediu && l.2.contains("devolve a ordem"))
    }
}

// ------------------------------------------------------------------------------------------------ as condicoes sobre o retrato
/// "campo op valor".
fn partes(x: &str) -> Option<(&str, &str, &str)> {
    let (i, op) = ["==", "!=", ">=", "<=", ">", "<"].iter().find_map(|op| x.find(op).filter(|i| *i > 0).map(|i| (i, *op)))?;
    let (campo, valor) = (x[..i].trim(), x[i + op.len()..].trim());
    (!campo.is_empty() && !valor.is_empty()).then_some((campo, op, valor))
}

/// `a.b` por ponto; `lista[nome]` acha o item com esse `nome`, ou o de numero tal.
fn no_retrato<'a>(r: &'a J, campo: &str) -> Option<&'a J> {
    campo.split('.').try_fold(r, |j, parte| {
        let (chave, resto) = parte.split_once('[').map_or((parte, None), |(c, r)| (c, Some(r.trim_end_matches(']'))));
        let j = match j {
            J::Obj(v) => &v.iter().find(|x| x.0 == chave)?.1,
            _ => return None,
        };
        match resto {
            None => Some(j),
            Some(q) => q.parse::<usize>().ok().and_then(|i| j.lista().get(i)).or_else(|| j.lista().iter().find(|x| x.get("nome").texto() == q)),
        }
    })
}

fn compara(atual: &J, op: &str, valor: &str) -> bool {
    use std::cmp::Ordering::*;
    let v = valor.trim_matches(['\'', '"']).to_lowercase();
    let ordem = if matches!(atual, J::Bool(_)) || matches!(v.as_str(), "true" | "false") {
        // sim ou nao: so' se sabe se e' igual
        return match op {
            "==" => atual.sim() == (v == "true"),
            "!=" => atual.sim() != (v == "true"),
            _ => false,
        };
    } else if let (Some(a), Some(b)) = (atual.num(), J::Texto(v.clone()).num()) {
        a.partial_cmp(&b)
    } else {
        let a = if let J::Texto(x) = atual { x.trim().to_lowercase() } else { atual.to_string() };
        Some(a.cmp(&v))
    };
    ordem.is_some_and(|o| match op {
        "==" => o == Equal,
        "!=" => o != Equal,
        ">=" => o != Less,
        "<=" => o != Greater,
        ">" => o == Greater,
        _ => o == Less,
    })
}

// ------------------------------------------------------------------------------------------------ miudezas
fn chave(e: &J, hoje: &str) -> String {
    format!("{}@{hoje}", e.get("id").texto())
}
fn data(dia: i64) -> String {
    let d = aaaammdd(dia);
    format!("{:04}-{:02}-{:02}", d / 10_000, d / 100 % 100, d % 100)
}
fn quando(t: Ns) -> String {
    let ms = t / 1_000_000;
    format!("{}T{}", data(dia_de(ms)), &hms(ms)[..8])
}
fn por(o: &mut J, k: &str, x: J) {
    if let J::Obj(v) = o {
        match v.iter_mut().find(|c| c.0 == k) {
            Some(c) => c.1 = x,
            None => v.push((k.into(), x)),
        }
    }
}

#[cfg(test)]
mod testes {
    use super::*;
    use crate::relogio::{dia_de_aaaammdd, inicio_do_dia};

    /// O motor de mentira: anota o que lhe pedem.
    struct Falso {
        ativos: [(i64, bool); N_ATIVOS],
        retrato: J,
        pedidos: Vec<String>,
        ditos: Vec<String>,
        ok: bool,
        log: PathBuf,
    }
    impl Motor for Falso {
        fn atender(&mut self, p: J) -> J {
            self.pedidos.push(p.get("comandos").to_string());
            self.registra("MOTOR", "COMANDO_MCP", &p.get("comandos").to_string().replace(',', ";"));
            obj! {"id" => p.get("id").texto(), "resultados" => vec![obj! {"acao" => "x", "ok" => self.ok}]}
        }
        fn ativos(&mut self) -> Option<[(i64, bool); N_ATIVOS]> {
            Some(self.ativos)
        }
        fn retrato(&mut self) -> J {
            self.retrato.clone()
        }
        fn diz(&mut self, ev: &'static str, obs: String) {
            self.ditos.push(format!("{ev} {obs}"));
        }
    }
    impl Falso {
        fn registra(&self, quem: &str, ev: &str, obs: &str) {
            let mut x = std::fs::read_to_string(&self.log).unwrap_or_default();
            x += &format!("2026-12-23 09:00:00,{quem},{ev},,0,0,0,0.00,{obs}\r\n");
            std::fs::write(&self.log, x).unwrap();
        }
    }

    struct Cena {
        pasta: PathBuf,
        a: Agenda,
        m: Falso,
    }
    impl Cena {
        fn nova(nome: &str) -> Cena {
            let pasta = std::env::temp_dir().join(format!("rtrader_agenda_{nome}_{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&pasta);
            std::fs::create_dir_all(&pasta).unwrap();
            let log = pasta.join("robo_multi_log.csv");
            let m = Falso { ativos: [(0, true); 3], retrato: J::Nulo, pedidos: vec![], ditos: vec![], ok: true, log };
            Cena { a: Agenda::nova(&pasta), pasta, m }
        }
        fn comandos(&self, itens: &str) {
            gravar(&self.pasta.join("agendamentos_mcp.json"), &format!(r#"{{"agendamentos": [{itens}]}}"#)).unwrap();
        }
        fn ordens(&self, itens: &str) {
            gravar(&self.pasta.join("ordens_manuais_agendadas.json"), &format!(r#"{{"ordens": [{itens}]}}"#)).unwrap();
        }
        /// quarta, 23/12/2026
        fn as_(&mut self, h: i64, min: i64, s: i64) -> bool {
            let t = (inicio_do_dia(dia_de_aaaammdd(20261223) * 86_400_000 + 43_200_000) + ((h * 60 + min) * 60 + s) * 1000) * 1_000_000;
            self.a.passo(t, &mut self.m)
        }
        fn feito(&self, id: &str) -> String {
            let j = ler(&self.pasta.join("agendamentos_mcp_execucoes.json")).unwrap_or(J::Nulo);
            j.get("execucoes").get(&format!("{id}@2026-12-23")).get("status").texto().to_string()
        }
        fn ordem(&self) -> String {
            ler(&self.pasta.join("ordens_manuais_agendadas.json")).unwrap().get("ordens").lista()[0].get("status").texto().to_string()
        }
        /// o motor caiu e subiu de novo
        fn sobe_de_novo(&mut self) {
            self.a = Agenda::nova(&self.pasta);
            self.m.pedidos.clear();
        }
    }

    fn item(id: &str, hora: &str, resto: &str) -> String {
        format!(r#"{{"id": "{id}", "ferramenta": "fechar_posicao", "hora": "{hora}", "recorrencia": "uma_vez", "data": "2026-12-23",
                   "comandos": [{{"acao": "fechar", "estrategia": "winfut"}}], "ativo": true{resto}}}"#)
    }

    #[test]
    fn na_hora_uma_vez_so_e_nunca_atrasado() {
        let mut c = Cena::nova("hora");
        c.comandos(&[item("a", "10:00", ""), item("b", "11:00", ""), item("c", "10:00", r#", "ativo": false"#).replacen(r#""ativo": true, "#, "", 1),
                     item("d", "10:00", "").replace("2026-12-23", "2026-10-13"),
                     item("e", "10:00", "").replace("uma_vez", "dias_uteis")].join(","));
        assert!(!c.as_(9, 59, 59) && c.m.pedidos.is_empty());
        c.as_(10, 0, 0);
        assert_eq!(c.m.pedidos, [r#"[{"acao": "fechar", "estrategia": "winfut"}]"#; 2], "o a e o e; o cancelado e o de outro dia, nao");
        assert_eq!((c.feito("a").as_str(), c.feito("e").as_str(), c.feito("c").as_str(), c.feito("d").as_str()), ("ok", "ok", "", ""));
        c.as_(10, 0, 1);
        c.sobe_de_novo();
        c.as_(10, 0, 30);
        assert!(c.m.pedidos.is_empty(), "nem depois de subir de novo");
        c.as_(11, 2, 1);
        assert_eq!((c.m.pedidos.len(), c.feito("b").as_str()), (0, "perdido"));
        std::fs::remove_dir_all(&c.pasta).unwrap();
    }

    #[test]
    fn revisao_marca_corrompida_nao_repete_uma_ordem() {
        let mut c = Cena::nova("marca_invalida");
        c.comandos(&[item("a", "10:00", ""), item("b", "10:00", "")].join(","));
        for ruim in ["", "{", "{}", r#"{"execucoes":[]}"#, r#"{"execucoes":{},"execucoes":{}}"#] {
            gravar(&c.a.arq_feitos, ruim).unwrap();
            c.as_(10, 0, 0);
            assert!(c.m.pedidos.is_empty(), "arquivo invalido: {ruim:?}");
            assert_eq!(std::fs::read_to_string(&c.a.arq_feitos).unwrap(), ruim);
        }
        assert_eq!(c.m.ditos.len(), 1, "nao inundar o registro");
        gravar(&c.a.arq_feitos, r#"{"execucoes":{"a@2026-12-23":{"status":"ok"}}}"#).unwrap();
        c.as_(10, 0, 1);
        assert_eq!(c.m.pedidos.len(), 1, "so b");
        assert_eq!(c.feito("b"), "ok");
        std::fs::remove_dir_all(&c.pasta).unwrap();
    }

    #[test]
    fn revisao_agendamento_duplicado_no_mesmo_lote() {
        let mut c = Cena::nova("duplo");
        c.comandos(&[item("a", "10:00", ""), item("a", "10:00", "")].join(","));
        c.as_(10, 0, 0);
        assert_eq!(c.m.pedidos.len(), 1);
        c.sobe_de_novo();
        c.as_(10, 0, 2);
        assert!(c.m.pedidos.is_empty());
        std::fs::remove_dir_all(&c.pasta).unwrap();
    }

    #[test]
    fn a_marca_vai_antes_e_sem_ela_nada_sai() {
        let mut c = Cena::nova("marca");
        c.comandos(&item("a", "10:00", ""));
        // o disco recusa a marca: ha' uma pasta com o nome do arquivo
        std::fs::create_dir(c.pasta.join("agendamentos_mcp_execucoes.json")).unwrap();
        c.as_(10, 0, 0);
        assert!(c.m.pedidos.is_empty() && c.m.ditos[0].starts_with("AGENDAMENTO_ERRO"), "{:?}", c.m.ditos);
        std::fs::remove_dir(c.pasta.join("agendamentos_mcp_execucoes.json")).unwrap();
        // caiu no meio: a marca ficou
        gravar(&c.a.arq_feitos, r#"{"execucoes": {"a@2026-12-23": {"status": "executando"}, "velho@2026-10-13": {"status": "ok"}}}"#).unwrap();
        c.sobe_de_novo();
        c.comandos(&[item("a", "10:00", ""), item("b", "10:00", "")].join(","));
        c.m.ok = false;
        c.as_(10, 0, 5);
        assert_eq!((c.m.pedidos.len(), c.feito("a").as_str(), c.feito("b").as_str()), (1, "executando", "erro"));
        assert!(std::fs::read_to_string(&c.a.arq_feitos).unwrap().contains("velho@2026-10-13"), "a historia fica");
        std::fs::remove_dir_all(&c.pasta).unwrap();
    }

    #[test]
    fn espera_a_condicao_ate_o_fim_da_janela() {
        let mut c = Cena::nova("condicao");
        c.comandos(&[item("a", "09:01", r#", "ate": "09:30", "condicoes": {"negociavel": "WIN", "com_posicao": "winfut"}"#),
                     item("b", "09:01", r#", "ate": "09:30", "condicoes": {"depois_de": "a", "sem_posicao": "WIN"}"#),
                     item("c", "09:01", r#", "ate": "09:02", "condicoes": {"com_posicao": "BIT"}"#)].join(","));
        c.m.ativos[0] = (1, false);
        assert!(c.as_(9, 1, 0) && c.as_(9, 1, 1));
        assert!(c.m.pedidos.is_empty());
        assert_eq!(c.m.ditos.len(), 3, "cada espera se diz uma vez: {:?}", c.m.ditos);
        c.m.ativos[0] = (1, true);
        assert!(c.as_(9, 1, 2), "o b espera a posicao zerar");
        assert_eq!((c.m.pedidos.len(), c.feito("a").as_str()), (1, "ok"));
        c.m.ativos[0] = (0, true);
        c.as_(9, 1, 3);
        assert_eq!((c.m.pedidos.len(), c.feito("b").as_str(), c.feito("c").as_str()), (2, "ok", ""));
        assert!(!c.as_(9, 2, 1));
        assert_eq!((c.m.pedidos.len(), c.feito("c").as_str()), (2, "expirado"));
        std::fs::remove_dir_all(&c.pasta).unwrap();
    }

    #[test]
    fn condicoes_sobre_o_retrato_e_sobre_o_registro() {
        let r = J::ler(r#"{"pnl": 250.5, "conta": "100002@90002", "estrategias": [{"nome": "winfut", "pos": 0}], "trava_global": {"armada": false}}"#).unwrap();
        for (x, vale) in [("pnl >= 250", true), ("pnl > 300", false), ("conta == 100002@90002", true), ("estrategias[winfut].pos == 0", true),
                          ("estrategias[0].pos != 0", false), ("trava_global.armada == false", true), ("trava_global.armada != false", false), ("pnl <= 250,5", true)] {
            let (campo, op, valor) = partes(x).unwrap();
            assert_eq!(compara(no_retrato(&r, campo).unwrap(), op, valor), vale, "{x}");
        }
        assert!(no_retrato(&r, "nada.disso").is_none() && partes("pnl 300").is_none());
        let mut c = Cena::nova("registro");
        c.m.retrato = r;
        c.m.registra("MOTOR", "ASSINADOS", "WING27");
        assert!(c.a.diario.houve("2026-12-23", "INSCRICAO_BOOT_FIM", "") && !c.a.diario.houve("2026-12-23", "TROCA_CONTA_AO_VIVO", ""));
        c.comandos(&[item("a", "10:00", r#", "ate": "11:00", "condicoes": {"evento": "saida~STOP", "estado": "pnl >= 250; estrategias[winfut].pos == 0"}"#)].join(","));
        c.m.registra("winfut", "SAIDA", "pelo alvo");
        assert!(c.as_(10, 0, 0));
        c.m.registra("winfut", "SAIDA", "pelo stop; de tudo");
        assert!(!c.as_(10, 0, 1));
        assert_eq!(c.m.pedidos.len(), 1);
        std::fs::remove_dir_all(&c.pasta).unwrap();
    }

    #[test]
    #[cfg(windows)]
    fn sem_conseguir_ler_as_marcas_nada_se_executa() {
        use std::os::windows::fs::OpenOptionsExt;
        let mut c = Cena::nova("marcas");
        c.comandos(&item("a", "10:00", ""));
        let marcas = c.pasta.join("agendamentos_mcp_execucoes.json");
        gravar(&marcas, r#"{"execucoes": {"a@2026-12-23": {"status": "ok"}}}"#).unwrap();
        // outro programa com o arquivo aberto por um instante, na 1a volta de quem acabou de subir
        let preso = std::fs::File::options().read(true).share_mode(0).open(&marcas).unwrap();
        let solta = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(60));
            drop(preso);
        });
        c.as_(10, 0, 5);
        solta.join().unwrap();
        c.as_(10, 0, 6);
        assert_eq!(c.m.pedidos.len(), 0, "ela ja' tinha sido feita, e ia de novo");
        std::fs::remove_dir_all(&c.pasta).unwrap();
    }

    #[test]
    fn revisao_abertura_duplicada_no_mesmo_lote() {
        let mut c = Cena::nova("dupla_abertura");
        let ordem = r#"{"id":"z","dia":"2026-12-23","label":"WIN","lado":1,"qtd":1,"ate":"09:15","status":"agendada"}"#;
        c.ordens(&format!("{ordem},{ordem}"));
        c.as_(8, 57, 0);
        c.as_(8, 57, 1);
        assert_eq!(c.m.pedidos.len(), 1);
        std::fs::remove_dir_all(&c.pasta).unwrap();
    }

    #[test]
    fn a_ordem_da_abertura_vai_uma_vez_so() {
        let ordem = r#"{"id": "z", "dia": "2026-12-23", "label": "WIN", "lado": 1, "qtd": 2, "ate": "09:15", "status": "agendada", "gain_pts": 100.0}"#;
        let mut c = Cena::nova("abertura");
        c.ordens(ordem);
        c.as_(8, 51, 0);
        assert!(c.m.pedidos.is_empty(), "o motor ainda pode subir de novo");
        c.as_(8, 57, 0);
        c.as_(8, 57, 1);
        assert_eq!(c.m.pedidos, [r#"[{"acao": "ordem_manual", "motivo": "agendada:z", "hora_saida": "09:15", "label": "WIN", "lado": 1, "qtd": 2, "gain_pts": 100}]"#]);
        assert_eq!(c.ordem(), "enfileirada");
        // caiu antes de a ordem sair: volta para a fila
        c.sobe_de_novo();
        c.as_(8, 58, 0);
        assert_eq!(c.m.pedidos.len(), 1);
        // uma leitura presa nao diz nada dela; o envio preso, sim: ninguem sabe se ela foi, e nao vai de novo
        let mut presa = Cena::nova("presa");
        presa.ordens(ordem);
        presa.as_(8, 57, 0);
        for (oque, vai) in [("a leitura da conta", 1), ("a ordem", 0)] {
            presa.m.registra("MOTOR", "ENVIO_PRESO", &format!("*** a DLL nao devolve {oque}: o motor sobe de novo ***"));
            presa.sobe_de_novo();
            presa.as_(9, 1, 0);
            assert_eq!(presa.m.pedidos.len(), vai, "{oque}");
        }
        std::fs::remove_dir_all(&presa.pasta).unwrap();
        // saiu, e o motor caiu: nao vai de novo
        c.m.registra("wdo", "ORDEM_ENVIADA", "de outro ativo");
        c.m.registra("winfut", "ORDEM_ENVIADA", "id=1");
        c.sobe_de_novo();
        c.as_(9, 5, 0);
        assert_eq!((c.m.pedidos.len(), c.ordem().as_str()), (0, "enviada"));
        // o motor subiu depois da hora, e a de ontem
        c.ordens(ordem);
        c.as_(9, 15, 0);
        assert_eq!((c.m.pedidos.len(), c.ordem().as_str()), (0, "perdida"));
        c.ordens(&ordem.replace("12-23", "12-22"));
        c.as_(9, 16, 0);
        assert_eq!((c.m.pedidos.len(), c.ordem().as_str()), (0, "vencida"));
        std::fs::remove_dir_all(&c.pasta).unwrap();
    }
}
