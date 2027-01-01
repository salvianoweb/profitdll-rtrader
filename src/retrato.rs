//! O retrato do motor para o painel e o MCP, uma vez por segundo. Quem decide so' copia os numeros (`Vista`); o texto e' montado
//! por quem grava.

use crate::ajustes::Ajustes;
use crate::comandos::mostra;
use crate::dll::{CONEXAO, ESTADO_DO_ATIVO};
use crate::gestao::{Niveis, Protecoes};
use crate::json::J;
use crate::mesa::{Ns, Papel};
use crate::motor::{Tempos, DECIDINDO, ESPERA, FAZENDO, NA_FILA, NO_AVISO};
use crate::nucleo::{Limite, Nucleo};
use crate::obj;
use crate::ponte::DaConta;
use crate::relogio::{aaaammdd, dia_de, hms};
use crate::tipos::*;
use std::sync::atomic::Ordering::Relaxed;

pub const VERSAO: &str = "RTrader 1.3.3";

#[derive(Clone, Copy)]
pub struct Perna {
    pub r: Ref,
    pub papel: Papel,
    pub lado: Lado,
    pub qtd: i64,
    pub preco: f64,
    pub disparo: f64,
}

#[derive(Clone)]
pub struct VistaMesa {
    pub posicao: i64,
    pub medio: f64,
    pub dono: Option<Dono>,
    pub realizado: f64,
    pub contratos: i64,
    pub flutuante: f64,
    pub ultimo: f64,
    pub bid: f64,
    pub ask: f64,
    pub hora: Ms,
    pub topo_em: Ns,
    pub vista: Option<i64>,
    pub em_duvida: bool,
    pub saindo: bool,
    pub niveis: Niveis,
    pub trail_armado: bool,
    pub manual: Protecoes,
    pub pernas: Vec<Perna>,
    pub fila: Option<&'static str>,
}

/// Tudo o que o painel mostra, copiado de uma vez pela thread que decide.
#[derive(Clone)]
pub struct Vista {
    pub t: Ns,
    pub aj: Ajustes,
    pub mesas: [VistaMesa; N_ATIVOS],
    pub ligado: [bool; N_DONOS],
    pub reprovado: [bool; N_SINAIS],
    pub qtd: [i64; N_SINAIS],
    pub ops: [i64; N_SINAIS],
    pub ganho: [f64; N_DONOS],
    pub limite_dono: [Limite; N_DONOS],
    pub limite_ativo: [Limite; N_ATIVOS],
    pub zeragem: [Option<i64>; N_ATIVOS],
    pub travado: [bool; N_ATIVOS],
    pub trava: Option<Motivo>,
    pub pico: f64,
    pub seguidas: i64,
    pub resultado: f64,
    pub nivel_perda: Option<f64>,
    pub sem_perda: Ns,
    pub u: f64,
    pub preparo: bool,
    pub dia_vale: bool,
    pub comecou: bool,
    pub espera: Tempos,
}

impl Vista {
    /// Nada aberto e nada a caminho: nem posicao, nem ordem viva, nem saida, nem fila.
    pub fn parada(&self) -> bool {
        self.mesas.iter().all(|m| m.posicao == 0 && m.pernas.is_empty() && !m.saindo && m.fila.is_none())
    }

    pub fn de(n: &Nucleo, t: Ns) -> Vista {
        let mesa = |a: Ativo| {
            let m = &n.mesas[a as usize];
            let vivas = m.vivas();
            VistaMesa {
                posicao: m.posicao, medio: m.medio, dono: m.dono, realizado: m.realizado, contratos: m.contratos, flutuante: m.flutuante(),
                ultimo: m.ultimo, bid: m.bid, ask: m.ask, hora: m.hora, topo_em: m.topo_em, vista: m.vista(), em_duvida: m.em_duvida(),
                saindo: m.saindo(), niveis: if m.posicao != 0 { m.niveis(&n.aj) } else { Niveis::default() },
                trail_armado: m.manual.trail_armado || m.op.is_some_and(|o| o.armado || o.passou), manual: m.manual.p,
                pernas: vivas.map(|o| Perna { r: o.r, papel: o.papel, lado: o.lado, qtd: o.resta(), preco: o.preco, disparo: o.disparo }).collect(),
                fila: n.fila[a as usize].map(|f| f.espera),
            }
        };
        Vista {
            t, aj: n.aj.clone(), mesas: Ativo::TODOS.map(mesa), ligado: n.ligado, reprovado: n.reprovado, qtd: n.qtd, ops: n.ops, ganho: n.ganho,
            limite_dono: n.limite_dono, limite_ativo: n.limite_ativo, zeragem: n.zeragem, travado: n.ativo_travado, trava: n.trava, pico: n.pico,
            seguidas: n.seguidas, resultado: n.resultado(), nivel_perda: n.nivel_perda(), sem_perda: n.sem_perda, u: n.preparo().u,
            preparo: n.preparo().pronto(), dia_vale: n.dia_vale, comecou: n.comecou(), espera: ESPERA.try_lock().map_or(Tempos::default(), |e| *e),
        }
    }

    /// Quais sinais podem operar, e com quantos contratos.
    pub fn sinais(&self) -> String {
        if N_SINAIS == 0 {
            return "nenhum".into();
        }
        Dono::SINAIS.map(|d| match d as usize {
            i if self.ligado[i] && !self.reprovado[i] => format!("{} ligado com {}", d.nome(), self.qtd[i]),
            _ => format!("{} desligado", d.nome()),
        }).join(", ")
    }
}

/// O que nao muda no dia.
pub struct Quem {
    pub conta: String,
    pub real: bool,
    pub tickers: [String; N_ATIVOS],
}

fn iso(t: Ns) -> String {
    let ms = t / 1_000_000;
    let d = aaaammdd(dia_de(ms));
    format!("{:04}-{:02}-{:02}T{}000-03:00", d / 10_000, d / 100 % 100, d % 100, hms(ms))
}
fn r2(x: f64) -> f64 {
    (x * 100.0).round() / 100.0
}
/// A linha das despesas, como a do painel antigo: o resultado que a corretora mostra, o custo estimado (com o sinal de menos,
/// para sempre se ver que e' despesa) e o que sobra. `contratos` = comprados + vendidos no dia, a mao e pelos sinais.
pub fn despesas(custo: &[f64; N_ATIVOS], contratos: [i64; N_ATIVOS], total: f64) -> String {
    let gasto: f64 = custo.iter().zip(contratos).map(|(c, n)| c * n as f64).sum();
    let por_contrato: Vec<String> = Ativo::TODOS.iter().map(|&a| format!("{} {:.2}", a.nome(), custo[a as usize])).collect();
    format!("PnL do dia: R$ {total:+.2} | despesas estimadas: R$ {:.2} ({} contratos; R$ {} por contrato) | liquido: R$ {:+.2}",
            0.0 - gasto, contratos.iter().sum::<i64>(), por_contrato.join(" / "), total - gasto)
}
/// A linha de baixo: o capital da conta, a meta e a perda que fecham tudo e travam, e a hora em que cada ativo e' zerado.
pub fn limites(aj: &Ajustes, perda: Option<f64>, zeragem: &[Option<i64>; N_ATIVOS]) -> String {
    let reais = |x: Option<f64>| x.map_or("sem limite".to_string(), |x| format!("R$ {x:+.2}"));
    let meta = aj.nivel_meta();
    let liquida = meta.map_or(String::new(), |m| format!(" (R$ {:.2} depois do IR)", m * (1.0 - aj.ir_pct)));
    let horas: Vec<String> = Ativo::TODOS.iter().map(|&a| {
        format!("{} {}", a.nome(), zeragem[a as usize].map_or("sem hora".into(), |z| format!("{:02}:{:02}", z / 3600, z / 60 % 60)))
    }).collect();
    let fundo = aj.nivel_liquidacao();
    let parte = fundo.map_or(String::new(), |_| format!(" ({:.0}% do capital)", aj.pct_liquidacao_total * 100.0));
    format!("capital da conta: R$ {:.2} | meta: {}{liquida} | perda: {} | liquidacao: {}{parte} | em qualquer das tres zera tudo e trava | zeragem do dia: {}",
            aj.capital_alocado, reais(meta), reais(perda), reais(fundo), horas.join(" / "))
}
fn por<T>(v: &[T; N_ATIVOS], f: impl Fn(Ativo, &T) -> J) -> J {
    J::Obj(Ativo::TODOS.iter().map(|&a| (a.nome().to_string(), f(a, &v[a as usize]))).collect())
}
/// Infinito nao cabe em JSON: sem limite = nulo.
fn teto(x: f64) -> J {
    if x.is_finite() && x < f64::MAX { J::Num(x) } else { J::Nulo }
}
/// Os nomes dos estados que a DLL da' ao ativo.
pub fn estado_do_ativo(e: i32) -> &'static str {
    match e {
        0 => "ABERTO",
        2 => "CONGELADO",
        3 => "INIBIDO",
        4 => "LEILAO",
        6 => "FECHADO",
        10 => "PRE_FECHAMENTO",
        13 => "PRE_ABERTURA",
        _ => "DESCONHECIDO",
    }
}

pub fn retrato(v: &Vista, q: &Quem, c: &DaConta, id: impl Fn(Ref) -> Option<i64>) -> J {
    let nomes = ["winfut", "wdo", "bit"];
    let agora_ms = v.t / 1_000_000;
    let id = |r: Ref| id(r).map_or(J::Nulo, |x| x.to_string().into());
    let custo = |m: &VistaMesa, a: Ativo| v.aj.custo[a as usize] * m.contratos as f64;
    let estrategias: Vec<J> = Ativo::TODOS.iter().map(|&a| {
        let m = &v.mesas[a as usize];
        obj! {"nome" => nomes[a as usize], "lote" => if a == Ativo::Win { v.qtd.first().copied().unwrap_or(1) } else { 1 }, "pos" => m.posicao, "preco_medio" => m.medio,
              "pnl_dia" => r2(m.realizado + m.flutuante - custo(m, a)), "pnl_real" => r2(m.realizado), "flut" => r2(m.flutuante),
              "contratos_executados" => m.contratos, "custo_estimado" => r2(-custo(m, a)), "travada" => v.travado[a as usize],
              "sinal" => m.dono.map(Dono::nome), "saindo" => m.saindo, "em_duvida" => m.em_duvida, "na_corretora" => m.vista,
              "protecoes" => obj! {"stop" => m.niveis.stop, "alvo" => m.niveis.alvo, "trailing_armado" => m.trail_armado, "manual" => mostra(m.manual),
                                   "zeragem" => v.zeragem[a as usize].map(|z| format!("{:02}:{:02}", z / 3600, z / 60 % 60))},
              "ordem_na_fila" => m.fila,
              "config" => obj! {"perda_maxima_dia" => teto(v.limite_ativo[a as usize].perda), "meta_ganho_dia" => teto(v.limite_ativo[a as usize].meta)}}
    }).collect();
    let sinais = Dono::TODOS.iter().map(|&d| {
        let i = d as usize;
        (d.nome().to_string(), obj! {"ligado" => v.ligado[i] && !v.reprovado.get(i).is_some_and(|r| *r), "reprovado_pela_regua" => v.reprovado.get(i).copied(),
            "quantidade" => v.qtd.get(i).copied(), "operacoes_hoje" => v.ops.get(i).copied(), "resultado_hoje" => r2(v.ganho[i]),
            "perda_maxima_dia" => teto(v.limite_dono[i].perda), "meta_ganho_dia" => teto(v.limite_dono[i].meta)})
    }).collect();
    let oco = Ativo::TODOS.iter().map(|&a| {
        let m = &v.mesas[a as usize];
        let perna = |p: Papel| m.pernas.iter().find(|x| x.papel == p).map(|x| {
            obj! {"id" => id(x.r), "qtd" => x.qtd, "preco" => if x.disparo > 0.0 { x.disparo } else { x.preco }, "limite" => x.preco}
        });
        (nomes[a as usize].to_string(), obj! {"stop" => perna(Papel::Stop), "gain" => perna(Papel::Alvo), "saida_aguardando" => m.saindo})
    }).collect();
    let da_corretora = |a: Ativo| {
        c.ativos[a as usize].map(|p| {
            let k = a.reais_por_ponto();
            let caixa = (p.vendas.0 as f64 * p.vendas.1 - p.compras.0 as f64 * p.compras.1) * k;
            let marca = p.posicao as f64 * v.mesas[a as usize].ultimo * k;
            obj! {"total" => r2(caixa + marca), "pos_liquida" => p.posicao, "custo_estimado" => r2(-v.aj.custo[a as usize] * (p.compras.0 + p.vendas.0) as f64)}
        })
    };
    let vivas: Vec<J> = c.vivas.iter().map(|(f, nossa)| {
        obj! {"id" => f.local.to_string(), "ticker" => f.ticker.as_str(), "lado" => if f.lado > 0 { "COMPRA" } else { "VENDA" }, "qtd" => f.qtd,
              "qtd_executada" => f.executada, "preco" => f.preco, "preco_stop" => if f.disparo > 0.0 { J::Num(f.disparo) } else { J::Nulo },
              "tipo" => f.tipo as i64, "status" => f.estado as i64, "origem" => if *nossa { "motor" } else { "FORA do motor" }}
    }).collect();
    let parametros = J::Obj(Ajustes::NOMES.iter().map(|n| {
        let valor = if Ajustes::POR_ATIVO.contains(n) {
            J::Obj(Ativo::TODOS.iter().map(|&a| (a.nome().to_string(), v.aj.ler(n, Some(a)).map_or(J::Nulo, J::Num))).collect())
        } else {
            v.aj.ler(n, None).map_or(J::Nulo, J::Num)
        };
        (n.to_string(), obj! {"valor" => valor})
    }).collect());
    let estados: Vec<i32> = ESTADO_DO_ATIVO.iter().map(|e| e.load(Relaxed)).collect();
    let leilao: Vec<J> = Ativo::TODOS.iter().filter(|a| matches!(estados[**a as usize], 2 | 3 | 4 | 13)).map(|a| a.nome().into()).collect();
    let realizado: f64 = Ativo::TODOS.iter().map(|&a| v.mesas[a as usize].realizado - custo(&v.mesas[a as usize], a)).sum();
    let win = &v.mesas[Ativo::Win as usize];
    let us = |x: Ns| r2(x as f64 / 1000.0);
    let dia = aaaammdd(dia_de(agora_ms));
    obj! {
        "timestamp" => iso(v.t), "dia" => format!("{:04}-{:02}-{:02}", dia / 10_000, dia / 100 % 100, dia % 100), "papel" => false,
        "versao_sistema" => VERSAO, "conta" => q.conta.as_str(), "conta_real" => q.real, "estrategias" => estrategias, "sinais" => J::Obj(sinais),
        "ultimo_preco" => por(&v.mesas, |_, m| m.ultimo.into()),
        "ultimo_preco_idade_s" => por(&v.mesas, |_, m| if m.hora > 0 { r2((agora_ms - m.hora) as f64 / 1000.0).into() } else { J::Nulo }),
        "ticker_por_label" => por(&q.tickers, |_, t| t.as_str().into()),
        "risco_ordens" => obj! {"parametros" => parametros, "capital" => v.aj.capital_alocado, "nivel_meta" => v.aj.nivel_meta(), "nivel_perda" => v.nivel_perda,
            "nivel_liquidacao" => v.aj.nivel_liquidacao()},
        "oco" => obj! {"ligado" => v.aj.oco_ligado, "estrategias" => J::Obj(oco)},
        "trava_global" => obj! {"armada" => v.trava.is_some(), "motivo" => v.trava.map(|m| format!("{m:?}")), "como_desarmar" => "destravar_tudo"},
        "gestao_risco" => obj! {"armada" => v.trava == Some(Motivo::Gestao), "pico_pnl_dia" => r2(v.pico), "perdas_consecutivas" => v.seguidas,
            "limites" => obj! {"perda_maxima_dia_global" => v.aj.perda_maxima_dia_global, "drawdown_maximo" => v.aj.drawdown_maximo,
                "perdas_consecutivas_max" => v.aj.perdas_consecutivas_max, "limite_contratos_individual" => v.aj.limite_contratos_individual,
                "limite_contratos_total" => v.aj.limite_contratos_total}},
        "override_perda" => obj! {"ativo" => v.t < v.sem_perda, "resta_s" => ((v.sem_perda - v.t) as f64 / 1e9).max(0.0)},
        "em_leilao" => leilao,
        "estado_ticker" => J::Obj(Ativo::TODOS.iter().map(|&a| {
            let e = estados[a as usize];
            (q.tickers[a as usize].clone(), obj! {"estado" => e as i64, "nome" => estado_do_ativo(e), "negociavel" => !matches!(e, 2 | 3 | 4 | 6 | 13)})
        }).collect()),
        "book" => obj! {"ticker" => q.tickers[0].as_str(), "melhor_bid" => win.bid, "melhor_ask" => win.ask, "fonte" => "pricedepth",
                        "idade_s" => if win.bid > 0.0 { J::Num(r2((v.t - win.topo_em) as f64 / 1e9)) } else { J::Nulo }},
        "pnl_aproximado_realizado" => r2(realizado), "pnl_total_com_flutuante" => r2(v.resultado),
        "pnl_conta_total" => J::Obj(Ativo::TODOS.iter().map(|&a| (a.nome().to_string(), da_corretora(a).unwrap_or(J::Nulo))).collect()),
        "ordens_abertas" => vivas,
        "preparo_dos_sinais" => obj! {"pronto" => v.preparo, "u" => if v.u.is_finite() { J::Num(v.u) } else { J::Nulo },
            "o_dia_vale" => v.dia_vale, "comecou" => v.comecou},
        "saude" => obj! {"cotacao_conectada" => CONEXAO.cotacao(), "roteamento" => CONEXAO.roteia(), "roteamento_ultimo_aviso" => CONEXAO.roteamento() as i64,
            "ultimo_aviso_da_dll_ha_s" => r2((v.t - CONEXAO.ultimo.load(Relaxed)) as f64 / 1e9),
            "negocios" => por(&[0u8; 3], |a, _| (CONEXAO.negocios[a as usize].load(Relaxed) as i64).into()),
            "livros" => por(&[0u8; 3], |a, _| (CONEXAO.livros[a as usize].load(Relaxed) as i64).into()),
            "ofertas" => obj! {"vieram" => por(&[0u8; 3], |a, _| (CONEXAO.ofertas[a as usize].load(Relaxed) as i64).into()),
                "na_fila" => CONEXAO.ofertas_na_fila.load(Relaxed), "perdidas" => CONEXAO.ofertas_perdidas.load(Relaxed) as i64},
            "nao_traduzidos" => CONEXAO.nao_traduzidos.load(Relaxed) as i64, "edicoes" => CONEXAO.edicoes.load(Relaxed) as i64,
            "espera_na_fila_us" => obj! {"n" => v.espera.n as i64, "p50" => us(v.espera.ate(0.5)), "p99" => us(v.espera.ate(0.99)), "pior" => us(v.espera.pior),
                "pior_as" => (v.espera.pior_em > 0).then(|| hms(v.espera.pior_em / 1_000_000))},
            // desde a ultima linha RAJADA
            "piores_de_agora" => J::Obj([("no_aviso", &NO_AVISO), ("na_fila", &NA_FILA), ("decidindo", &DECIDINDO)].map(|(nome, p)| {
                (nome.to_string(), p.olha().map_or(J::Nulo, |(ns, em, que)| obj! {"us" => us(ns), "as" => hms(em / 1_000_000), "com" => FAZENDO[que.min(6)]}))
            }).into())},
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_linha_diz_quais_sinais_operam() {
        let mut n = Nucleo::novo(Ajustes::default());
        let diz = |n: &Nucleo| Vista::de(n, 0).sinais();
        let v = diz(&n);
        assert!(Dono::SINAIS.iter().all(|d| v.contains(&format!("{} ligado com 1", d.nome()))), "{v}");
        n.ligado[0] = false;
        (n.reprovado[N_SINAIS - 1], n.qtd[N_SINAIS - 1]) = (true, 2);
        let v = diz(&n);
        for d in [Dono::SINAIS[0], Dono::SINAIS[N_SINAIS - 1]] {
            assert!(v.contains(&format!("{} desligado", d.nome())), "o da regua tambem: {v}");
        }
    }

    #[test]
    fn parada_e_sem_posicao_e_sem_nada_a_caminho() {
        let v = || Vista::de(&Nucleo::novo(Ajustes::default()), 0);
        assert!(v().parada());
        let perna = Perna { r: 1, papel: Papel::Stop, lado: Lado::Venda, qtd: 1, preco: 0.0, disparo: 0.0 };
        let mudas: [fn(&mut VistaMesa, Perna); 4] = [|m, _| m.posicao = -1, |m, p| m.pernas.push(p), |m, _| m.saindo = true, |m, _| m.fila = Some("espera")];
        for muda in mudas {
            for a in 0..N_ATIVOS {
                let mut v = v();
                muda(&mut v.mesas[a], perna);
                assert!(!v.parada());
            }
        }
    }

    #[test]
    fn a_linha_das_despesas() {
        let custo = [0.25, 1.20, 0.25];
        assert_eq!(despesas(&custo, [50, 0, 0], -27.0),
                   "PnL do dia: R$ -27.00 | despesas estimadas: R$ -12.50 (50 contratos; R$ WIN 0.25 / WDO 1.20 / BIT 0.25 por contrato) | liquido: R$ -39.50");
        let v = despesas(&custo, [2, 4, 2], 30.0);
        assert!(v.contains("despesas estimadas: R$ -5.80 (8 contratos") && v.ends_with("liquido: R$ +24.20"), "{v}");
        let z = [Some(18 * 3600 + 600), Some(18 * 3600 + 600), Some(19 * 3600 + 3000)];
        let aj = Ajustes::default();
        assert_eq!(limites(&aj, aj.nivel_perda(), &z),
                   "capital da conta: R$ 10000.00 | meta: R$ +250.00 (R$ 200.00 depois do IR) | perda: R$ -200.00 | liquidacao: R$ -5000.00 (50% do capital) \
                    | em qualquer das tres zera tudo e trava | zeragem do dia: WIN 18:10 / WDO 18:10 / BIT 19:50");
        let livre = Ajustes { meta_liquida_pct: 0.0, ..Ajustes::default() };
        assert!(limites(&livre, None, &[None; 3]).contains("meta: sem limite | perda: sem limite") );
        // sem negocio nenhum: zero, e nao "-0.00"
        assert!(despesas(&custo, [0; 3], 0.0).contains("despesas estimadas: R$ 0.00 (0 contratos"));
    }
}
