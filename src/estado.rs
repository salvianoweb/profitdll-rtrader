//! O que o motor precisa lembrar entre uma subida e outra. A POSICAO vem sempre da corretora; daqui saem o dono dela, as
//! protecoes do operador, as travas e as contas do dia.

use crate::comandos::{mostra, protecoes, Comandos};
use crate::gestao::GestaoManual;
use crate::json::J;
use crate::mesa::{DeAntes, Fato, Ns, Papel};
use crate::nucleo::Nucleo;
use crate::obj;
use crate::relogio::{aaaammdd, dia_de};
use crate::tipos::*;

const S: Ns = 1_000_000_000;

/// O que a corretora mostra de um ativo na subida: a posicao e o que ja' se comprou e vendeu hoje (contratos, preco medio).
#[derive(Clone, Copy, Debug, Default)]
pub struct NaCorretora {
    pub posicao: i64,
    pub medio: f64,
    pub compras: (i64, f64),
    pub vendas: (i64, f64),
}

const MOTIVOS: [Motivo; 13] = [Motivo::Stop, Motivo::Alvo, Motivo::Trailing, Motivo::Piso, Motivo::Zeragem, Motivo::Prazo, Motivo::Operador,
                               Motivo::MetaDoDia, Motivo::PerdaDoDia, Motivo::Liquidacao, Motivo::Gestao, Motivo::Residuo, Motivo::Reinicio];
fn motivo(j: &J) -> Option<Motivo> {
    MOTIVOS.into_iter().find(|m| format!("{m:?}") == j.texto())
}

/// So' os dados da retomada. A decisao os copia no mesmo evento que a vista do painel.
/// A ronda monta o JSON sem ler de novo o nucleo, mesmo se a conta mudar antes da gravacao.
pub(crate) struct Estado {
    dia: i64,
    comecou: bool,
    dias: Vec<(i64, f64)>,
    resultado: f64,
    mesas: [EstadoMesa; N_ATIVOS],
    trava: Option<Motivo>,
    nivel_disparado: Option<f64>,
    avisou_perda: bool,
    pico: f64,
    seguidas: i64,
    sem_perda: Ns,
    ativo_travado: [bool; N_ATIVOS],
    ganho: [f64; N_DONOS],
    ops: [i64; N_SINAIS],
    reprovado: [bool; N_SINAIS],
    historia: [Vec<(i64, f64)>; N_SINAIS],
    sessao: J,
}

struct EstadoMesa {
    ativo: Ativo,
    posicao: i64,
    medio: f64,
    dono: Option<Dono>,
    realizado: f64,
    contratos: i64,
    manual: GestaoManual,
    saindo: Option<Motivo>,
    abrindo: i64,
    esperava: bool,
}

/// A conta de cada dono, pelo nome: tirar ou por um sinal nao passa a de um para o outro. `historia` = os pregoes com
/// operacao, com o de hoje.
fn donos(n: &Estado, dia: i64) -> J {
    J::Obj(Dono::TODOS.iter().map(|&d| {
        let i = d as usize;
        let mut v = obj! {"ganho" => n.ganho[i]};
        if let (true, J::Obj(v)) = (d.sinal(), &mut v) {
            let hoje = (n.ops[i] > 0).then_some((dia, n.ganho[i]));
            let h = n.historia[i].iter().copied().chain(hoje).map(|x| J::from(vec![x.0.into(), x.1.into()])).collect::<Vec<_>>();
            v.extend([("ops".into(), n.ops[i].into()), ("reprovado".into(), n.reprovado[i].into()), ("historia".into(), h.into())]);
        }
        (d.nome().into(), v)
    }).collect())
}

impl Estado {
    pub(crate) fn de(n: &Nucleo, c: &Comandos, agora: Ns) -> Self {
        let dia = if n.comecou() { n.dia() } else { dia_de(agora / 1_000_000) };
        let mesas = n.mesas.each_ref().map(|m| {
            let i = m.ativo as usize;
            let entra = m.vivas().find(|o| matches!(o.papel, Papel::Entrada | Papel::Dobra));
            // o que o operador pediu e ainda nao executou: a ordem da fila, a rajada e a limite no livro
            let espera = n.fila[i].is_some() || n.rajada[i].is_some() || m.dono == Some(Dono::Manual) && entra.is_some_and(|o| o.preco > 0.0);
            let e = EstadoMesa {
                ativo: m.ativo, posicao: m.posicao, medio: m.medio, dono: m.dono, realizado: m.realizado, contratos: m.contratos,
                manual: m.manual, saindo: m.por_que_sai(), abrindo: entra.map_or(0, |o| o.lado.sinal()), esperava: espera,
            };
            // a que se espera a corretora mostrar segue no estado: outra subida ainda precisa dela
            let Some(g) = m.de_antes().filter(|g| m.posicao == 0 && g.medio > 0.0) else { return e };
            let mut manual = GestaoManual::default();
            manual.p = g.protecoes;
            manual.rearmar(g.armado.unwrap_or_default());
            EstadoMesa { posicao: g.posicao, medio: g.medio, dono: g.dono, manual, saindo: g.saindo, ..e }
        });
        Self {
            dia, comecou: n.comecou(), dias: n.dias.clone(), resultado: n.resultado(), mesas,
            trava: n.trava, nivel_disparado: n.nivel_disparado, avisou_perda: n.avisou_perda, pico: n.pico,
            seguidas: n.seguidas, sem_perda: n.sem_perda, ativo_travado: n.ativo_travado,
            ganho: n.ganho, ops: n.ops, reprovado: n.reprovado, historia: n.historia.clone(), sessao: c.sessao(),
        }
    }

    pub(crate) fn json(&self) -> J {
        let dia = self.dia;
        let mut dias: Vec<J> = self.dias.iter().filter(|d| d.0 < dia && d.0 > dia - 40).map(|d| J::from(vec![d.0.into(), d.1.into()])).collect();
        dias.push(vec![dia.into(), self.resultado.into()].into());
        let mesas = self.mesas.iter().map(|m| {
            let (melhor, trail, piso) = m.manual.armado();
            obj! {"ativo" => m.ativo.nome(), "posicao" => m.posicao, "medio" => m.medio, "dono" => m.dono.map(Dono::nome),
                  "realizado" => m.realizado, "contratos" => m.contratos, "protecoes" => mostra(m.manual.p),
                  "melhor" => melhor, "trail" => trail, "piso" => piso, "saindo" => m.saindo.map(|x| format!("{x:?}")),
                  "abrindo" => m.abrindo, "esperava" => m.esperava}
        }).collect::<Vec<_>>();
        obj! {"dia" => dia, "data" => aaaammdd(dia), "dias" => dias, "comecou" => self.comecou, "mesas" => mesas,
              "trava" => self.trava.map(|t| format!("{t:?}")), "nivel" => self.nivel_disparado, "avisou" => self.avisou_perda,
              "pico" => self.pico, "seguidas" => self.seguidas, "sem_perda_ate_s" => self.sem_perda.max(0) / S,
              "travados" => self.ativo_travado.iter().map(|t| J::from(*t)).collect::<Vec<_>>(),
              "donos" => donos(self, dia), "sessao" => self.sessao.clone()}
    }
}

/// Interface para quem precisa do documento pronto na mesma thread.
pub fn guardar(n: &Nucleo, c: &Comandos, agora: Ns) -> J {
    Estado::de(n, c, agora).json()
}

/// Na subida, com as ordens antigas ja' canceladas e a corretora ja' lida. `j` = o ultimo estado gravado (ou `J::Nulo`).
pub fn retomar(n: &mut Nucleo, c: &mut Comandos, j: &J, agora: Ns, la: [NaCorretora; N_ATIVOS], out: &mut Vec<Comando>,
               fatos: &mut Vec<Fato>) {
    let hoje = dia_de(agora / 1_000_000);
    n.contas_de = hoje;
    let antes_de_hoje = |j: &J| -> Vec<(i64, f64)> {
        let par = |d: &J| if let [d, x] = d.lista() { d.int().zip(x.num()).filter(|d| d.0 < hoje) } else { None };
        j.lista().iter().filter_map(par).collect()
    };
    n.dias.extend(antes_de_hoje(j.get("dias")));
    for d in Dono::SINAIS {
        let x = j.get("donos").get(d.nome());
        n.historia[d as usize] = antes_de_hoje(x.get("historia"));
        n.reprovado[d as usize] = x.get("reprovado").sim();
    }
    let mesmo_dia = j.get("dia").int() == Some(hoje);
    if mesmo_dia {
        n.trava = motivo(j.get("trava"));
        n.nivel_disparado = j.get("nivel").num();
        n.avisou_perda = j.get("avisou").sim();
        n.pico = j.get("pico").num().unwrap_or(0.0);
        n.seguidas = j.get("seguidas").int().unwrap_or(0);
        n.sem_perda = j.get("sem_perda_ate_s").int().map_or(n.sem_perda, |s| s * S);
        for (k, t) in j.get("travados").lista().iter().take(N_ATIVOS).enumerate() {
            n.ativo_travado[k] = t.sim();
        }
        for d in Dono::TODOS {
            n.ganho[d as usize] = j.get("donos").get(d.nome()).get("ganho").num().unwrap_or(0.0);
        }
        for d in Dono::SINAIS {
            n.ops[d as usize] = j.get("donos").get(d.nome()).get("ops").int().unwrap_or(0);
        }
        if j.get("comecou").sim() && !n.comecou() {
            n.dia_perdido(hoje, fatos);
        }
        c.retomar_sessao(n, j.get("sessao"));
    }
    for a in Ativo::TODOS {
        let nada = J::Nulo;
        let antes = if mesmo_dia { j.get("mesas").lista().iter().find(|m| m.get("ativo").texto() == a.nome()).unwrap_or(&nada) } else { &nada };
        let k = la[a as usize];
        let (tinha, custo) = (antes.get("posicao").int().unwrap_or(0), n.aj.custo[a as usize]);
        // a que ainda estava entrando quando o motor caiu tambem e' a de antes
        let era = if tinha != 0 { tinha } else { antes.get("abrindo").int().unwrap_or(0) };
        let mesma = k.posicao != 0 && era.signum() == k.posicao.signum();
        let nome = antes.get("dono").texto();
        let dono = Dono::TODOS.into_iter().find(|d| d.nome() == nome);
        // a de um sinal que saiu do motor fecha, como a de qualquer sinal num reinicio
        let orfa = (mesma || k.posicao == 0) && dono.is_none() && !nome.is_empty();
        // o realizado do dia sai do que a corretora comprou e vendeu: conta tambem o que fechou com o motor fora
        let (qc, qv) = (k.compras.0 as f64, k.vendas.0 as f64);
        let realizado = if k.compras.0 - k.vendas.0 == k.posicao && qc + qv > 0.0 {
            (qv * k.vendas.1 - qc * k.compras.1 + k.posicao as f64 * k.medio) * a.reais_por_ponto()
        } else if qc + qv > 0.0 {
            // ha' posicao de outro dia no meio: so' o que se comprou E vendeu hoje e' resultado de hoje
            qc.min(qv) * (k.vendas.1 - k.compras.1) * a.reais_por_ponto()
        } else {
            antes.get("realizado").num().unwrap_or(0.0)
        };
        let eram = antes.get("contratos").int().unwrap_or(0);
        let contratos = (k.compras.0 + k.vendas.0).max(eram);
        // zero, e nenhum contrato a mais desde que o motor caiu: nada fechou a que havia, e a corretora ainda nao a mostra (ou nao respondeu)
        let nao_mostra = era != 0 && k.posicao == 0 && k.compras.0 + k.vendas.0 <= eram;
        let realizado = if nao_mostra { antes.get("realizado").num().unwrap_or(0.0) } else { realizado };
        // o que fechou com o motor fora e' de quem tinha a posicao
        if tinha != 0 && !mesma {
            let sabia = antes.get("realizado").num().unwrap_or(0.0);
            let taxa = custo * (contratos - antes.get("contratos").int().unwrap_or(0)) as f64;
            n.ganho[dono.unwrap_or(Dono::Manual) as usize] += realizado - sabia - taxa;
        }
        // nada mais se negociou com o motor fora: o que armou e a saida em curso ainda sao desta posicao
        let intacta = mesma && contratos - antes.get("contratos").int().unwrap_or(0) == (tinha - k.posicao).abs();
        let saindo = motivo(antes.get("saindo")).filter(|_| intacta || nao_mostra);
        if antes.get("esperava").sim() && !(mesma && tinha == 0) {
            fatos.push(Fato::Aviso { ativo: a, texto: "a ordem do operador que esperava (ou a rajada) se perdeu no reinicio: mande de novo" });
        }
        let vale = mesma || nao_mostra;
        let armado = (antes.get("melhor").num(), antes.get("trail").sim(), antes.get("piso").sim());
        let g = DeAntes {
            posicao: era, medio: antes.get("medio").num().unwrap_or(k.medio), dono: dono.filter(|_| vale), orfa,
            protecoes: if vale { protecoes(antes.get("protecoes")) } else { Default::default() },
            armado: Some(armado).filter(|_| tinha != 0 && (intacta || nao_mostra)), saindo,
        };
        n.na_mesa(agora, a, out, fatos, |m, cx| {
            m.realizado = realizado;
            m.contratos = contratos;
            if k.posicao != 0 {
                m.assumir(cx, g, k.posicao, k.medio);
            } else if nao_mostra {
                m.esperar_a_de_antes(cx, g);
            }
        });
    }
    if !mesmo_dia {
        n.passar_a_regua(fatos);
    }
    n.reconferir(agora, out, fatos);
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn a_foto_da_retomada_independe_das_mudancas_seguintes() {
        let t = 1_797_253_200_000_000_000;
        let dia = dia_de(t / 1_000_000);
        let mut n = Nucleo::novo(crate::ajustes::Ajustes::default());
        let mut c = Comandos::novo(&mut n, "", false).0;
        c.retomar_sessao(&mut n, &obj! {"max_ordens_minuto" => 7i64});
        n.trava = Some(Motivo::PerdaDoDia);
        n.ativo_travado[1] = true;
        n.nivel_disparado = Some(-70.0);
        n.avisou_perda = true;
        n.sem_perda = t + S;
        n.dias = vec![(dia - 40, 4.0), (dia - 39, -2.0), (dia, 99.0), (dia + 1, 100.0)];
        n.historia[0] = vec![(dia - 41, 3.0)];
        n.ganho[0] = 6.5;
        n.ops[0] = 1;
        n.reprovado[0] = true;
        let m = &mut n.mesas[0];
        m.posicao = 2;
        m.medio = 166_500.0;
        m.ultimo = m.medio;
        m.dono = Some(Dono::Manual);
        m.manual.p.stop_pts = Some(120.0);
        m.manual.rearmar((Some(80.0), true, false));
        let foto = Estado::de(&n, &c, t);
        c.virar_o_dia(&mut n);
        n.historia[0].clear();
        n.dias.clear();
        n.mesas[0] = crate::mesa::Mesa::nova(Ativo::Win);
        n.trava = None;
        drop((c, n));

        let j = foto.json();
        assert_eq!(j.get("dia").int(), Some(dia));
        assert!(!j.get("comecou").sim());
        assert_eq!(j.get("sessao").get("max_ordens_minuto").int(), Some(7));
        assert_eq!(j.get("trava").texto(), "PerdaDoDia");
        assert!(j.get("travados").lista()[1].sim() && j.get("avisou").sim());
        assert_eq!(j.get("nivel").num(), Some(-70.0));
        assert_eq!(j.get("sem_perda_ate_s").int(), Some(t / S + 1));
        let dias = j.get("dias").lista();
        assert_eq!(dias.len(), 2);
        assert_eq!(dias[0], J::from(vec![(dia - 39).into(), (-2.0).into()]));
        assert_eq!(dias[1].lista()[0].int(), Some(dia));
        let sinal = j.get("donos").get(Dono::SINAIS[0].nome());
        assert!(sinal.get("reprovado").sim());
        assert_eq!(sinal.get("historia").lista().len(), 2);
        assert_eq!(sinal.get("historia").lista()[1].lista()[1].num(), Some(6.5));
        let win = &j.get("mesas").lista()[0];
        assert_eq!(win.get("posicao").int(), Some(2));
        assert_eq!(win.get("protecoes").get("stop_pts").num(), Some(120.0));
        assert_eq!(win.get("melhor").num(), Some(80.0));
        assert!(win.get("trail").sim() && !win.get("piso").sim());
        assert_eq!(j, foto.json());
    }
}
