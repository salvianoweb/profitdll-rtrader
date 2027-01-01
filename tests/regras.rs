//! O motor inteiro (nucleo, comandos e corretora falsa) do jeito que o operador o usa: comandos em JSON, como o MCP manda.
//! Roda nas duas compilacoes: a de producao, sem sinal (`cargo test`), e a dos sinais de prova (`--features ensaio`).

use rtrader::ajustes::Ajustes;
use rtrader::comandos::{Comandos, Externo, Mundo};
use rtrader::corretora::{Corretora, Jeito};
use rtrader::estado::{self, NaCorretora};
use rtrader::json::J;
use rtrader::mesa::{Fato, Herdada, Papel};
use rtrader::nucleo::Nucleo;
use rtrader::tipos::*;

const MS: i64 = 1_000_000;
const S: i64 = 1000 * MS;
const DIA: i64 = 1_797_217_200_000 * MS; // 14/12/2026 00:00 de Brasilia
fn as_(h: i64, m: i64) -> i64 {
    DIA + (h * 3600 + m * 60) * S
}

/// O 1o e o ultimo slot: as regras do motor nao dependem de qual sinal esta' em cada um.
const A: Dono = Dono::TODOS[0];
const B: Dono = Dono::TODOS[N_SINAIS.saturating_sub(1)];

struct M {
    n: Nucleo,
    k: Comandos,
    c: Corretora,
    t: i64,
    preco: [f64; 3],
    fatos: Vec<Fato>,
    fora: Vec<Externo>,
}

const CALMA: Jeito = Jeito { ida_entrada: (10, 10), ida: (10, 10), volta: (5, 5), deslize: 0.0, recusa: 0.0, parcial: 0.0, some: 0.0 };

impl M {
    fn novo(h: i64, m: i64, real: bool) -> M {
        let mut n = Nucleo::novo(Ajustes::default());
        let (k, ruins) = Comandos::novo(&mut n, "", real);
        assert!(ruins.is_empty());
        let mut x = M { n, k, c: Corretora::nova(CALMA, 7), t: as_(h, m), preco: [166_500.0, 5_500.0, 500_000.0],
                        fatos: vec![], fora: vec![] };
        for a in Ativo::TODOS {
            x.negocio(a, x.preco[a as usize]);
        }
        x
    }
    fn evento(&mut self, ev: Evento) {
        let mut out = vec![];
        self.n.evento(self.t, &ev, &mut out, &mut self.fatos);
        self.c.receber(self.t, &out, |_| false);
    }
    fn negocio(&mut self, a: Ativo, p: f64) {
        self.preco[a as usize] = p;
        self.c.negocio(self.t, a, p);
        self.evento(Evento::Negocio(a, Negocio { ms: self.t / MS, preco: p, qtd: 1, tipo: 2, ..Default::default() }));
        self.anda(0);
    }
    /// Deixa passar `ms`, com os avisos chegando e o motor acordando a cada 5 ms se tiver o que fazer.
    fn anda(&mut self, ms: i64) {
        let fim = self.t + ms * MS;
        loop {
            self.c.chegar(self.t);
            while let Some((_, ev)) = self.c.aviso(self.t) {
                self.evento(ev);
                self.c.chegar(self.t);
            }
            if self.n.urgente() || self.t % S < 5 * MS {
                self.evento(Evento::Tempo);
            }
            self.k.quando_der(&mut Mundo { n: &mut self.n, agora: self.t, out: &mut vec![], fatos: &mut self.fatos, fora: &mut self.fora });
            if self.t >= fim {
                return;
            }
            self.t += 5 * MS;
        }
    }
    fn vai(&mut self, a: Ativo, p: f64) {
        self.negocio(a, p);
        self.anda(200);
    }
    fn cmd(&mut self, s: &str) -> J {
        let s = s.replace("@A", A.nome()).replace("@B", B.nome());
        let j = J::ler(&format!(r#"{{"id": "x", "comandos": [{s}]}}"#)).unwrap();
        let mut out = vec![];
        let r = self.k.atender(&mut Mundo { n: &mut self.n, agora: self.t, out: &mut out, fatos: &mut self.fatos, fora: &mut self.fora }, &j);
        self.c.receber(self.t, &out, |_| false);
        self.anda(200);
        assert_eq!(r.get("id").texto(), "x");
        r.get("resultados").lista()[0].clone()
    }
    fn ok(&mut self, s: &str) -> J {
        let r = self.cmd(s);
        assert!(r.get("ok").sim(), "{s} -> {r}");
        r
    }
    fn nao(&mut self, s: &str) -> String {
        let r = self.cmd(s);
        assert!(!r.get("ok").sim(), "{s} -> {r}");
        r.get("erro").texto().into()
    }
    fn pos(&self, a: Ativo) -> i64 {
        assert_eq!(self.n.mesas[a as usize].posicao, self.c.posicao[a as usize], "a conta do motor e' a da corretora");
        self.c.posicao[a as usize]
    }
    fn vivas(&self, a: Ativo) -> usize {
        self.c.vivas(a)
    }
}
use Ativo::*;

#[test]
fn o_manual_nos_tres_ativos() {
    let mut m = M::novo(10, 0, true);
    for (a, nome, stop, alvo) in [(Win, "WINFUT", 200, 300), (Wdo, "WDO", 5, 10), (Bit, "BITF27", 1000, 2000)] {
        m.ok(&format!(r#"{{"acao": "ordem_manual", "label": "{nome}", "lado": 1, "qtd": 2, "stop_pts": {stop}, "gain_pts": {alvo}}}"#));
        assert_eq!((m.pos(a), m.vivas(a)), (2, 2), "{nome}: 2 contratos, o stop e o alvo na corretora");
    }
    // cada ativo tem a sua vida: o alvo do WDO fecha so' o WDO
    m.vai(Wdo, 5_510.0);
    assert_eq!((m.pos(Win), m.pos(Wdo), m.pos(Bit)), (2, 0, 2));
    assert_eq!((m.vivas(Wdo), m.vivas(Win)), (0, 2), "a perna que sobrou foi cancelada");
    m.ok(r#"{"acao": "zerar_tudo"}"#);
    assert_eq!((m.pos(Win), m.pos(Bit), m.vivas(Win), m.vivas(Bit)), (0, 0, 0, 0));
    assert!((m.n.resultado() - (2.0 * 10.0 * 10.0 - 2.0 * 2.0 * (0.25 + 1.20 + 0.25))).abs() < 1e-6, "{}", m.n.resultado());
}

#[test]
fn mesmo_lado_aumenta_contrario_reduz_fecha_e_vira() {
    let mut m = M::novo(10, 0, true);
    m.ok(r#"{"acao": "ordem_manual", "lado": 1, "qtd": 2, "stop_pts": 500}"#);
    m.ok(r#"{"acao": "ordem_manual", "lado": "COMPRA", "qtd": 3}"#);
    assert_eq!(m.pos(Win), 5);
    assert_eq!(m.n.mesas[0].ordens().iter().filter(|o| o.viva()).map(|o| o.resta()).collect::<Vec<_>>(), [5], "o stop cobre os 5");
    m.ok(r#"{"acao": "ordem_manual", "lado": -1, "qtd": 1}"#);
    assert_eq!(m.pos(Win), 4);
    m.ok(r#"{"acao": "ordem_manual", "lado": -1, "qtd": 6}"#);
    m.anda(300);
    assert_eq!(m.pos(Win), -2, "virou");
    m.ok(r#"{"acao": "ordem_manual", "lado": 1, "qtd": 2}"#);
    assert_eq!((m.pos(Win), m.vivas(Win)), (0, 0));
}

#[test]
fn a_ordem_do_operador_espera_e_vence() {
    let mut m = M::novo(9, 30, true);
    m.evento(Evento::Leilao(Win, true));
    let r = m.ok(r#"{"acao": "ordem_manual", "lado": 1, "qtd": 1}"#);
    assert!(r.get("na_fila").sim() && r.get("aviso").texto().contains("leilao"), "{r}");
    // uma nova substitui a que esperava: nunca saem as duas
    assert!(m.ok(r#"{"acao": "ordem_manual", "lado": -1, "qtd": 2}"#).get("substituiu_a_que_esperava").sim());
    m.evento(Evento::Leilao(Win, false));
    m.anda(300);
    assert_eq!(m.pos(Win), 0, "o leilao acabou, mas ainda sem preco fresco");
    m.vai(Win, 166_510.0);
    assert_eq!(m.pos(Win), -2);
    m.ok(r#"{"acao": "fechar", "estrategia": "WIN"}"#);
    m.evento(Evento::Leilao(Wdo, true));
    m.ok(r#"{"acao": "ordem_manual", "label": "WDO", "lado": 1, "qtd": 1, "validade_min": 1}"#);
    m.anda(61_000);
    m.evento(Evento::Leilao(Wdo, false));
    m.vai(Wdo, 5_500.0);
    assert_eq!(m.pos(Wdo), 0, "venceu");
    m.ok(r#"{"acao": "ordem_manual", "label": "WDO", "lado": 1, "qtd": 1, "hora_entrada": "09:35"}"#);
    m.anda(60_000);
    assert_eq!(m.pos(Wdo), 0);
    m.t = as_(9, 35);
    m.vai(Wdo, 5_500.0);
    assert_eq!(m.pos(Wdo), 1);
    assert!(m.nao(r#"{"acao": "ordem_manual", "lado": 1, "qtd": 1, "hora_entrada": "25:00"}"#).contains("HH:MM"));
}

#[test]
fn o_livro_fresco_tambem_libera_depois_do_leilao() {
    let mut m = M::novo(10, 0, true);
    m.evento(Evento::Leilao(Bit, true));
    m.ok(r#"{"acao": "ordem_manual", "label": "BIT", "lado": 1, "qtd": 1}"#);
    m.evento(Evento::Leilao(Bit, false));
    m.evento(Evento::Topo(Bit, 500_020.0, 500_000.0));
    m.anda(100);
    assert_eq!(m.pos(Bit), 0, "livro cruzado nao libera");
    m.evento(Evento::Topo(Bit, 500_000.0, 500_020.0));
    m.anda(100);
    assert_eq!(m.pos(Bit), 1);
}

#[test]
fn a_trava_em_reais_numa_operacao_aberta() {
    let mut m = M::novo(10, 0, true);
    m.ok(r#"{"acao": "ordem_manual", "lado": 1, "qtd": 1}"#);
    m.vai(Win, 166_800.0); // R$ 60
    m.ok(r#"{"acao": "manual_operacao", "label": "WIN", "trail_gatilho_pts": 300, "trail_dist_pts": 100, "piso_ganho_reais": 40}"#);
    m.vai(Win, 166_800.0);
    let r = m.ok(r#"{"acao": "listar_manual", "label": "WIN"}"#);
    assert_eq!((r.get("stop").num(), r.get("trailing_armado").sim()), (Some(166_700.0), true), "{r}");
    m.anda(1100);
    m.vai(Win, 166_900.0);
    m.anda(1100);
    assert_eq!(m.n.mesas[0].ordens().iter().find(|o| o.viva()).unwrap().disparo, 166_800.0, "a perna subiu junto");
    m.vai(Win, 166_795.0);
    assert_eq!((m.pos(Win), m.vivas(Win)), (0, 0));
    assert!(m.n.resultado() > 55.0);
}

#[test]
fn a_meta_fecha_tudo_e_trava() {
    let mut m = M::novo(10, 0, true);
    m.ok(r#"{"acao": "ordem_manual", "lado": 1, "qtd": 2}"#);
    m.ok(r#"{"acao": "ordem_manual", "label": "WDO", "lado": -1, "qtd": 1, "stop_pts": 20}"#);
    m.vai(Win, 167_140.0); // 640 pts x 2 x 0,20 = R$ 256; menos as taxas, passa de R$ 250
    assert_eq!((m.pos(Win), m.pos(Wdo), m.vivas(Wdo)), (0, 0, 0));
    assert_eq!(m.n.trava, Some(Motivo::MetaDoDia));
    let r = m.ok(r#"{"acao": "ordem_manual", "lado": 1, "qtd": 1}"#);
    assert!(r.get("aviso").texto().contains("travada"), "{r}");
    m.anda(1000);
    assert_eq!(m.pos(Win), 0);
    // soltar com o resultado ainda acima nao trava de novo no mesmo nivel; a ordem que esperava sai
    m.ok(r#"{"acao": "destravar_tudo"}"#);
    m.vai(Win, 167_140.0);
    assert_eq!((m.pos(Win), m.n.trava), (1, None));
    // mudar o nivel ao vivo, para um que o resultado ja' passou, fecha na hora
    m.ok(r#"{"acao": "set_risco_ordens", "atributo": "meta_liquida_pct", "valor": 0.01}"#);
    assert_eq!((m.pos(Win), m.n.trava), (0, Some(Motivo::MetaDoDia)));
}

#[test]
fn a_perda_fecha_e_o_override_suspende() {
    let mut m = M::novo(10, 0, true);
    m.ok(r#"{"acao": "ordem_manual", "lado": -1, "qtd": 4}"#);
    m.vai(Win, 166_715.0);
    assert_eq!(m.pos(Win), -4);
    assert!(m.fatos.iter().any(|f| matches!(f, Fato::Aviso { texto, .. } if texto.contains("perto da perda"))));
    m.vai(Win, 166_750.0); // 250 x 4 x 0,20 = R$ 200
    assert_eq!((m.pos(Win), m.n.trava), (0, Some(Motivo::PerdaDoDia)));
    m.ok(r#"{"acao": "destravar_meta_tudo"}"#);
    assert!(m.n.trava.is_some(), "destravar a meta nao solta a perda");
    m.ok(r#"{"acao": "override_perda", "valor": 10}"#);
    m.ok(r#"{"acao": "ordem_manual", "lado": -1, "qtd": 1}"#);
    m.vai(Win, 166_900.0);
    assert_eq!(m.pos(Win), -1, "suspensa");
    m.ok(r#"{"acao": "set_risco_ordens", "atributo": "pct_liquidacao", "valor": 0.021}"#);
    m.ok(r#"{"acao": "override_perda", "valor": 0}"#);
    m.vai(Win, 166_900.0);
    assert_eq!((m.pos(Win), m.n.trava), (0, Some(Motivo::PerdaDoDia)));
}

#[test] #[cfg(feature = "ensaio")] // precisa de um sinal
fn o_nome_curto_do_sinal_vale() {
    let mut m = M::novo(10, 0, true);
    // o MCP pode mandar o nome sem a versao: ligar, desligar e o horario tem de chegar ao prova2a05
    m.ok(r#"{"acao": "definir_parametro_agente", "nome": "sinal_ligado_prova2", "valor": false, "permanente": false}"#);
    assert_eq!(m.n.ligado, [true, false, true]);
    m.ok(r#"{"acao": "definir_parametro_agente", "nome": "sinal_ligado_prova2", "valor": true, "permanente": false}"#);
    assert_eq!(m.n.ligado, [true; 3]);
    m.ok(r#"{"acao": "definir_parametro_agente", "nome": "prova2_hora_fim", "valor": "12:00", "permanente": false}"#);
    assert_eq!((m.n.janela[0].1, m.n.janela[1].1), (86_400, 43_200));
    m.ok(r#"{"acao": "remover_parametro_sessao", "nome": "prova2_hora_fim"}"#);
    assert_eq!(m.n.janela[1].1, 86_400);
    m.ok(r#"{"acao": "set_qtd_sinal", "sinal": "prova2", "multiplicador": 2}"#);
    assert_eq!(m.n.qtd, [1, 2]);
    // um pedaco do numero nao serve
    for x in ["prova", "prov", "pr", "prova2a"] {
        assert!(m.nao(&format!(r#"{{"acao": "set_qtd_sinal", "sinal": "{x}", "multiplicador": 2}}"#)).contains("desconhecido"), "{x}");
    }
}

#[test]
fn a_liquidacao_da_metade_do_capital_nao_se_suspende() {
    let mut m = M::novo(10, 0, true);
    assert_eq!(m.n.aj.nivel_liquidacao(), Some(-5_000.0), "50% de R$ 10 mil");
    m.ok(r#"{"acao": "set_risco_ordens", "atributo": "capital_alocado", "valor": 4000}"#);
    m.ok(r#"{"acao": "ordem_manual", "lado": -1, "qtd": 4}"#);
    // a perda do dia suspensa: nada segura ate' o fundo, R$ 2 mil = 2.500 pontos x 4 x 0,20
    m.ok(r#"{"acao": "override_perda", "valor": 60}"#);
    m.vai(Win, 168_900.0);
    assert_eq!((m.pos(Win), m.n.trava), (-4, None));
    m.vai(Win, 169_000.0);
    assert_eq!((m.pos(Win), m.n.trava), (0, Some(Motivo::Liquidacao)));
    // so' o destravar_tudo a solta
    for x in [r#"{"acao": "destravar_perda_tudo"}"#, r#"{"acao": "destravar_meta_tudo"}"#, r#"{"acao": "override_perda", "valor": 60}"#,
              r#"{"acao": "liberar_disjuntores", "multiplicador": 2}"#] {
        m.ok(x);
        assert_eq!(m.n.trava, Some(Motivo::Liquidacao), "{x}");
    }
    m.ok(r#"{"acao": "destravar_tudo"}"#);
    assert_eq!(m.n.trava, None);
}

#[test]
fn a_perda_da_semana() {
    let mut m = M::novo(10, 0, true);
    // 14/12/2026 e' segunda: a sexta, 11/12, e' da semana passada; o mes conta as duas
    let hoje = rtrader::relogio::dia_de(m.t / MS);
    m.n.dias = vec![(hoje - 3, -999.0)];
    m.ok(r#"{"acao": "ordem_manual", "lado": 1, "qtd": 1}"#);
    m.ok(r#"{"acao": "set_risco_ordens", "atributo": "perda_max_semana", "valor": 300}"#);
    assert_eq!(m.pos(Win), 1, "a semana passada nao conta");
    m.ok(r#"{"acao": "fechar"}"#);
    m.anda(24 * 3600 * 1000);
    m.preco[0] = 166_500.0;
    m.vai(Win, 166_500.0);
    m.n.dias = vec![(hoje, -250.0)];
    m.ok(r#"{"acao": "set_risco_ordens", "atributo": "perda_max_semana", "valor": 300}"#);
    m.ok(r#"{"acao": "ordem_manual", "lado": 1, "qtd": 1}"#);
    m.vai(Win, 166_300.0);
    assert_eq!(m.pos(Win), 1);
    m.vai(Win, 166_245.0);
    assert_eq!((m.pos(Win), m.n.trava), (0, Some(Motivo::PerdaDoDia)));
}

#[test]
fn margem_teto_e_janela_barram_so_a_entrada() {
    let mut m = M::novo(10, 0, true);
    assert!(m.ok(r#"{"acao": "ordem_manual", "lado": 1, "qtd": 65}"#).get("aviso").texto().contains("margem"));
    m.ok(r#"{"acao": "cancelar_ordem_manual"}"#);
    m.ok(r#"{"acao": "set_risco_ordens", "atributo": "teto_contratos", "ativo": "BIT", "valor": 2}"#);
    let r = m.cmd(r#"{"acao": "checar_limites", "label": "BIT", "qtd": 3}"#);
    assert_eq!(r.get("bloqueios").to_string(), r#"["contratos"]"#);
    assert!(m.ok(r#"{"acao": "checar_limites", "label": "BIT", "qtd": 2}"#).get("bloqueios").lista().is_empty());
    m.ok(r#"{"acao": "ordem_manual", "lado": 1, "qtd": 1}"#);
    m.ok(r#"{"acao": "travar_tudo"}"#);
    m.ok(r#"{"acao": "set_risco_ordens", "atributo": "entrada_fim_hhmm", "ativo": "WIN", "valor": 930}"#);
    assert!(m.ok(r#"{"acao": "ordem_manual", "lado": 1, "qtd": 1}"#).get("na_fila").sim());
    m.ok(r#"{"acao": "fechar", "estrategia": "WIN"}"#);
    assert_eq!(m.pos(Win), 0, "fechar passa por qualquer trava");
}

#[test]
fn a_zeragem_fecha_e_o_adiamento_vale() {
    let mut m = M::novo(18, 9, true);
    m.ok(r#"{"acao": "ordem_manual", "lado": 1, "qtd": 1}"#);
    m.ok(r#"{"acao": "ordem_manual", "label": "BIT", "lado": 1, "qtd": 1}"#);
    m.ok(r#"{"acao": "definir_parametro_agente", "nome": "zeragem_hora_win", "valor": "18:15", "permanente": false}"#);
    m.t = as_(18, 11);
    m.anda(1000);
    assert_eq!(m.pos(Win), 1, "adiada para 18:15");
    m.t = as_(18, 15);
    m.anda(1000);
    assert_eq!((m.pos(Win), m.pos(Bit)), (0, 1), "o BIT zera as 19:50");
    assert!(m.ok(r#"{"acao": "ordem_manual", "lado": 1, "qtd": 1}"#).get("aviso").texto().contains("zeragem"));
    m.ok(r#"{"acao": "definir_parametro_agente", "nome": "zeragem_hora_win", "valor": "18:29", "permanente": false}"#);
    assert_eq!(m.n.zeragem[0], Some(18 * 3600 + 24 * 60), "nunca entra no leilao de fechamento");
    m.t = as_(19, 50);
    m.anda(1000);
    assert_eq!(m.pos(Bit), 0);
}

#[test]
fn a_rajada_manda_uma_por_negocio() {
    let mut m = M::novo(10, 0, true);
    assert!(m.nao(r#"{"acao": "rajada_manual", "n": 5, "lado": 1}"#).contains("confirmar"));
    m.ok(r#"{"acao": "rajada_manual", "n": 5, "lado": 1, "confirmar": true}"#);
    for k in 0..8 {
        m.negocio(Win, 166_500.0);
        m.anda(20);
        assert!(m.n.mesas[0].exposicao() <= k + 1);
    }
    m.anda(500);
    assert_eq!((m.pos(Win), m.n.rajada[0].is_none()), (5, true));
    m.ok(r#"{"acao": "zerar_tudo"}"#);
    m.ok(r#"{"acao": "rajada_manual", "n": 4, "lado": 1, "alternar": true, "confirmar": true}"#);
    for _ in 0..8 {
        m.vai(Win, 166_500.0);
        assert!((0..=1).contains(&m.pos(Win)));
    }
    assert_eq!((m.pos(Win), m.n.rajada[0].is_none()), (0, true));
    m.ok(r#"{"acao": "rajada_manual", "n": 9, "lado": 1, "confirmar": true}"#);
    m.negocio(Win, 166_500.0);
    assert_eq!(m.ok(r#"{"acao": "parar_rajada_manual"}"#).get("despachadas").int(), Some(1));
}

#[test]
fn o_teto_de_ordens_por_minuto_segura_a_rajada_sem_perder() {
    let mut m = M::novo(10, 0, true);
    m.ok(r#"{"acao": "set_risco_ordens", "atributo": "max_ordens_minuto", "valor": 3}"#);
    m.ok(r#"{"acao": "rajada_manual", "n": 5, "lado": 1, "confirmar": true}"#);
    for _ in 0..20 {
        m.vai(Win, 166_500.0);
    }
    assert_eq!(m.pos(Win), 3);
    m.anda(61_000);
    for _ in 0..5 {
        m.vai(Win, 166_500.0);
    }
    assert_eq!(m.pos(Win), 5);
}

#[test]
fn a_ordem_cedo_abre_o_caminho_e_nada_executa() {
    let mut m = M::novo(10, 0, true);
    let mut out = vec![];
    assert!(m.n.abrir_caminhos(m.t, &mut out).is_err() && out.is_empty(), "no pregao, nunca");
    m.t = as_(8, 52);
    m.n.abrir_caminhos(m.t, &mut out).unwrap();
    assert_eq!(out.len(), 3);
    assert!(out.iter().all(|c| matches!(c, Comando::Limite { lado: Lado::Compra, qtd: 1, preco, .. } if *preco == 0.01)));
    let refs: Vec<Ref> = out.iter().map(|c| if let Comando::Limite { r, .. } = c { *r } else { 0 }).collect();
    let final_ = |e| Situacao { executada: 0, medio: 0.0, estado: e };
    m.evento(Evento::Ordem(refs[0], final_(EstadoOrdem::Recusada)));
    m.evento(Evento::Ordem(refs[1], final_(EstadoOrdem::Recusada)));
    // a do BIT ficou viva: 3 s depois o motor a cancela, uma vez
    let pede = |m: &mut M, s: i64| {
        let mut n = 0;
        for _ in 0..s * 200 {
            m.t += 5 * MS;
            let mut out = vec![];
            m.n.evento(m.t, &Evento::Tempo, &mut out, &mut m.fatos);
            n += out.iter().filter(|c| **c == Comando::Cancelar { r: refs[2] }).count();
        }
        n
    };
    assert_eq!(pede(&mut m, 5), 1);
    m.evento(Evento::Cancelamento(refs[2], false));
    assert_eq!(pede(&mut m, 25), 2, "sem o fim dela, pede de novo a cada 10 s");
    m.evento(Evento::Ordem(refs[2], final_(EstadoOrdem::Cancelada)));
    assert!(!m.n.urgente() && m.n.mesas.iter().all(|x| x.livre()));
}

#[test]
fn posicao_do_celular_e_adotada_na_hora_e_solta_quando_fecha() {
    let mut m = M::novo(10, 0, true);
    m.c.posicao[1] = 2;
    m.evento(Evento::Fora(Wdo, Lado::Compra, 2, 5_500.0));
    assert_eq!((m.pos(Wdo), m.n.mesas[1].dono), (2, Some(Dono::Manual)));
    m.ok(r#"{"acao": "manual_operacao", "label": "WDO", "stop_pts": 10, "gain_pts": 20}"#);
    assert_eq!(m.vivas(Wdo), 2);
    m.c.posicao[1] = 0;
    m.evento(Evento::Fora(Wdo, Lado::Venda, 2, 5_510.0));
    m.anda(200);
    assert_eq!((m.pos(Wdo), m.vivas(Wdo)), (0, 0), "fechou por fora: nenhuma perna fica");
    assert_eq!(m.n.mesas[1].realizado, 200.0);
}

#[test]
fn a_saida_do_motor_que_cruza_com_a_do_celular_nao_deixa_sobra() {
    // o operador zera pelo celular no mesmo instante em que o motor manda a saida: as duas vendas executam
    let depois = |ms: i64| {
        let mut m = M::novo(10, 0, true);
        m.ok(r#"{"acao": "ordem_manual", "lado": 1, "qtd": 1}"#);
        m.anda(200);
        assert_eq!(m.pos(Win), 1);
        m.ok(r#"{"acao": "fechar", "estrategia": "WIN"}"#);
        assert_eq!(m.pos(Win), 0);
        m.anda(ms - 185); // o comando ja' andou 200 ms, e a saida executou aos 15
        m.c.posicao[0] = -1;
        m.evento(Evento::Fora(Win, Lado::Venda, 1, 166_500.0));
        m.anda(1000);
        (m.pos(Win), m.c.posicao[0], m.n.mesas[0].dono)
    };
    assert_eq!(depois(200), (0, 0, None), "a sobra do cruzamento fecha sozinha");
    // o aviso de uma ordem de fora so' sai 300 ms depois de ela aparecer: a do celular que executou logo depois da nossa
    for ms in [320, 450, 600] {
        assert_eq!(depois(ms), (0, 0, None), "{ms} ms: a sobra do cruzamento fecha sozinha");
    }
    assert_eq!(depois(700), (-1, -1, Some(Dono::Manual)), "a posicao que o operador abriu depois e' dele");
    assert_eq!(depois(2000), (-1, -1, Some(Dono::Manual)), "a posicao que o operador abriu depois e' dele");
}

#[test]
fn a_leitura_da_corretora_vale_quando_nenhum_aviso_explicou() {
    let mut m = M::novo(10, 0, true);
    m.ok(r#"{"acao": "ordem_manual", "lado": 1, "qtd": 1, "stop_pts": 200}"#);
    m.c.posicao[0] = 0;
    for k in 0..10 {
        m.evento(Evento::Posicao(Win, 0, 0.0));
        if k < 4 {
            assert_eq!(m.n.mesas[0].posicao, 1, "a leitura atrasa: espera a carencia");
        }
        m.anda(1000);
    }
    assert_eq!((m.pos(Win), m.vivas(Win)), (0, 0));
}

#[test]
fn com_a_adocao_desligada_a_posicao_de_fora_e_so_aviso() {
    let mut m = M::novo(10, 0, true);
    m.ok(r#"{"acao": "set_risco_ordens", "atributo": "adocao_desktop_manual", "valor": 0}"#);
    m.evento(Evento::Fora(Win, Lado::Compra, 1, 166_500.0));
    assert_eq!(m.n.mesas[0].posicao, 0);
}

#[test]
fn fechar_a_limite_e_o_alvo_na_corretora() {
    let mut m = M::novo(10, 0, true);
    m.ok(r#"{"acao": "ordem_manual", "lado": 1, "qtd": 1, "stop_pts": 200}"#);
    m.ok(r#"{"acao": "fechar", "estrategia": "agente_win", "preco_limite": 166600}"#);
    assert_eq!((m.pos(Win), m.vivas(Win)), (1, 2));
    m.vai(Win, 166_600.0);
    assert_eq!((m.pos(Win), m.vivas(Win)), (0, 0));
}

#[test]
fn a_ordem_a_limite_do_operador_descansa_cancela_e_expira() {
    let mut m = M::novo(10, 0, true);
    m.ok(r#"{"acao": "ordem_manual", "lado": 1, "qtd": 1, "preco_limite": 166000}"#);
    assert_eq!((m.pos(Win), m.vivas(Win)), (0, 1));
    assert_eq!(m.ok(r#"{"acao": "cancelar_ordem_manual"}"#).get("canceladas_no_livro").int(), Some(1));
    assert_eq!(m.vivas(Win), 0);
    m.ok(r#"{"acao": "ordem_manual", "lado": 1, "qtd": 1, "preco_limite": 166000, "hora_saida": "10:02"}"#);
    m.t = as_(10, 2);
    m.anda(1000);
    assert_eq!((m.vivas(Win), m.n.mesas[0].livre()), (0, true));
    m.ok(r#"{"acao": "ordem_manual", "lado": 1, "qtd": 1, "preco_limite": 166000, "gain_pts": 100}"#);
    m.vai(Win, 165_995.0);
    assert_eq!((m.pos(Win), m.vivas(Win)), (1, 1), "executou e ganhou o alvo");
}

#[test] #[cfg(feature = "ensaio")] // precisa de um sinal
fn os_ajustes_tem_camadas_e_voltam() {
    let mut m = M::novo(10, 0, true);
    m.ok(r#"{"acao": "set_risco_ordens", "atributo": "margem_contrato", "ativo": "WDO", "valor": 130, "permanente": true}"#);
    m.ok(r#"{"acao": "set_risco_ordens", "atributo": "margem_contrato", "ativo": "WDO", "valor": 120}"#);
    assert_eq!(m.n.aj.margem_contrato[1], 120.0);
    assert_eq!(m.k.permanentes(), "margem_contrato|WDO=130\n");
    m.ok(r#"{"acao": "restaurar_regras_dia"}"#);
    assert_eq!(m.n.aj.margem_contrato[1], 130.0);
    m.ok(r#"{"acao": "remover_override_permanente", "chave": "margem_contrato|WDO"}"#);
    assert_eq!((m.n.aj.margem_contrato[1], m.k.permanentes().as_str()), (130.0, ""), "o vivo nao muda; o gravado sai");
    m.k.virar_o_dia(&mut m.n);
    assert_eq!(m.n.aj.margem_contrato[1], 150.0);
    m.ok(r#"{"acao": "set_qtd_sinal", "sinal": "todos", "multiplicador": 3}"#);
    m.ok(r#"{"acao": "definir_parametro_agente", "nome": "sinal_ligado_@A", "valor": false, "permanente": false}"#);
    assert_eq!((m.n.qtd, m.n.ligado), ([3; N_SINAIS], std::array::from_fn(|k| k != 0)));
    assert_eq!(m.ok(r#"{"acao": "listar_regras_alteradas"}"#).get("total_alteradas").int(), Some(N_SINAIS as i64 + 1));
    m.ok(r#"{"acao": "remover_parametro_sessao", "nome": "sinal_ligado_@A"}"#);
    m.ok(r#"{"acao": "remover_qtd_sinal_sessao", "sinal": "@A"}"#);
    assert_eq!((m.n.qtd, m.n.ligado), (std::array::from_fn(|k| if k == 0 { 1 } else { 3 }), [true; N_DONOS]));
    // o que esta' gravado volta na subida; a linha que nao presta nao derruba
    let mut n = Nucleo::novo(Ajustes::default());
    let (_, ruins) = Comandos::novo(&mut n, "margem_contrato|BIT=60\nzeragem|WIN=-1\nlixo=1\nir_pct=7\n", true);
    assert_eq!((n.aj.margem_contrato[2], n.zeragem[0], ruins.len(), n.aj.ir_pct), (60.0, None, 2, 0.20));
}

#[test]
fn o_sinal_desligado_gravado_sobe_desligado_e_so_ele() {
    let gravado = &format!("margem_contrato|BIT=60\nmargem_contrato|WDO=130\nsinal_ligado|{}=0\n", B.nome());
    let mut n = Nucleo::novo(Ajustes::default());
    let (mut k, ruins) = Comandos::novo(&mut n, gravado, true);
    assert_eq!((ruins.len(), n.ligado), (0, std::array::from_fn(|k| k != B as usize)));
    assert_eq!(&k.permanentes(), gravado, "o que o motor grava de novo e' o mesmo");
    k.virar_o_dia(&mut n);
    assert_eq!(n.ligado, std::array::from_fn(|k| k != B as usize), "vale no pregao seguinte");
    assert_eq!(n.pode_abrir(as_(10, 0), B, Ativo::Win, 1), Err("o sinal esta' desligado (set_sinal_win)"));
    // o ajuste de um sinal que saiu do motor e' recusado, e a subida segue
    let (_, ruins) = Comandos::novo(&mut n, "sinal_ligado|antigo3=0\nmargem_contrato|BIT=46\n", true);
    assert_eq!((ruins.len(), n.aj.margem_contrato[2]), (1, 46.0));
}

#[test]
fn as_ordens_pelo_id_e_o_encerramento_vao_a_quem_fala_com_a_dll() {
    let mut m = M::novo(10, 0, true);
    m.ok(r#"{"acao": "cancelar_ordem", "order_id": "26122100012345"}"#);
    m.ok(r#"{"acao": "alterar_ordem", "order_id": 77, "preco": 166000}"#);
    assert!(m.nao(r#"{"acao": "alterar_ordem", "order_id": 77}"#).contains("ao menos"));
    m.ok(r#"{"acao": "trocar_conta", "conta": "simulador", "reiniciar": true}"#);
    assert_eq!(m.fora.len(), 3);
    assert!(matches!(&m.fora[2], Externo::Encerrar { codigo: 76, conta: Some(c), .. } if c == "simulador"));
}

#[test]
fn encerrar_fecha_as_posicoes_antes_e_so_sai_com_a_corretora_confirmando() {
    let mut m = M::novo(10, 0, true);
    m.ok(r#"{"acao": "ordem_manual", "lado": 1, "qtd": 2, "stop_pts": 200}"#);
    assert!(m.nao(r#"{"acao": "encerrar_motor"}"#).contains("confirmar"));
    assert_eq!((m.pos(Win), m.fora.len()), (2, 0));
    assert!(m.ok(r#"{"acao": "encerrar_motor", "confirmar": true}"#).get("fecha_as_posicoes").sim());
    assert_eq!((m.pos(Win), m.vivas(Win)), (0, 0));
    assert!(matches!(&m.fora[..], [Externo::Encerrar { codigo: 0, conta: None, .. }]), "{:?}", m.fora);
    assert_eq!(m.n.pode_abrir(m.t, A, Win, 1), Err("o motor vai encerrar ou trocar de conta"));
    // sem zerar: sai ja', e a posicao fica com as pernas na corretora
    let mut m = M::novo(10, 0, true);
    m.ok(r#"{"acao": "ordem_manual", "lado": 1, "qtd": 2, "stop_pts": 200}"#);
    m.ok(r#"{"acao": "encerrar_motor", "confirmar": true, "zerar": false}"#);
    assert_eq!((m.pos(Win), m.vivas(Win), m.fora.len()), (2, 1, 1));
    // a corretora recusa a saida: o motor fica, protegendo, e avisa
    let mut m = M::novo(10, 0, true);
    m.ok(r#"{"acao": "ordem_manual", "lado": 1, "qtd": 1}"#);
    m.c.jeito.recusa = 1.0;
    m.ok(r#"{"acao": "encerrar_motor", "confirmar": true}"#);
    m.anda(61_000);
    assert_eq!((m.pos(Win), m.fora.len(), m.n.depois.is_none()), (1, 0, true));
    assert!(m.fatos.iter().any(|f| matches!(f, Fato::Aviso { texto, .. } if texto.contains("desistiu"))));
}

#[test] #[cfg(feature = "ensaio")] // precisa de um sinal
fn a_troca_de_conta_espera_as_ordens_e_leva_so_o_mercado() {
    let mut m = M::novo(10, 0, true);
    assert!(m.nao(r#"{"acao": "trocar_conta", "conta": "real"}"#).contains("ja'"));
    assert!(m.nao(r#"{"acao": "trocar_conta", "conta": "swing"}"#).contains("confirmar"));
    m.ok(r#"{"acao": "set_qtd_sinal", "sinal": "@A", "multiplicador": 3}"#);
    m.ok(r#"{"acao": "set_risco_ordens", "atributo": "max_ordens_minuto", "valor": 7}"#);
    m.ok(r#"{"acao": "ordem_manual", "lado": 1, "qtd": 1, "gain_pts": 100}"#);
    assert!(m.nao(r#"{"acao": "trocar_conta", "conta": "simulador"}"#).contains("ordem viva"));
    m.ok(r#"{"acao": "trocar_conta", "conta": "simulador", "ao_fechar": true}"#);
    m.ok(r#"{"acao": "ordem_manual", "label": "WDO", "lado": 1, "qtd": 1}"#);
    m.anda(1000);
    assert_eq!((m.pos(Win), m.pos(Wdo), m.fora.len()), (1, 0, 0), "nada abre enquanto espera");
    m.ok(r#"{"acao": "cancelar_ordem_manual", "label": "WDO"}"#);
    m.vai(Win, 166_610.0);
    m.anda(200);
    assert!(matches!(&m.fora[..], [Externo::Encerrar { codigo: 77, conta: Some(c), .. }] if c == "simulador"), "{:?}", m.fora);
    // o nucleo da outra conta
    let (ganhou, dia) = (m.n.resultado(), m.n.dia());
    assert!(ganhou > 0.0);
    let mut n = Nucleo::novo(Ajustes::default());
    let mut k = Comandos::novo(&mut n, "", false).0;
    n.mercado_de(&mut m.n);
    k.sinais_de(&mut n, &m.k);
    estado::retomar(&mut n, &mut k, &J::Nulo, m.t, Default::default(), &mut vec![], &mut vec![]);
    assert_eq!((n.dia(), n.dia_vale, n.mesas[0].ultimo, n.resultado()), (dia, m.n.dia_vale, 166_610.0, 0.0));
    assert_eq!((n.qtd[0], n.aj.max_ordens_minuto), (3, 30), "o sinal segue ajustado; o risco e' o da conta nova");
    assert!(n.quieto(true) && n.depois.is_none());
}

/// Sobe um motor novo com o que o velho gravou e o que a corretora mostra.
fn reiniciar(m: &mut M, la: [NaCorretora; 3]) {
    let gravado = J::ler(&estado::guardar(&m.n, &m.k, m.t).to_string()).unwrap();
    for r in m.c.ordens_vivas() {
        m.c.receber(m.t, &[Comando::Cancelar { r }], |_| false);
    }
    m.t += 60 * S;
    m.c.chegar(m.t);
    while m.c.aviso(m.t).is_some() {}
    m.n = Nucleo::novo(Ajustes::default());
    m.n.comecar_em(1_000_000);
    m.k = Comandos::novo(&mut m.n, "", true).0;
    let mut out = vec![];
    estado::retomar(&mut m.n, &mut m.k, &gravado, m.t, la, &mut out, &mut m.fatos);
    m.c.receber(m.t, &out, |_| false);
    m.anda(200);
}

#[test]
fn o_reinicio_no_meio_do_pregao() {
    let mut m = M::novo(10, 0, true);
    m.ok(r#"{"acao": "set_risco_ordens", "atributo": "max_ordens_minuto", "valor": 7}"#);
    m.ok(r#"{"acao": "ordem_manual", "lado": 1, "qtd": 2, "stop_pts": 200, "gain_pts": 400}"#);
    m.ok(r#"{"acao": "ordem_manual", "label": "WDO", "lado": -1, "qtd": 1, "stop_pts": 10}"#);
    m.ok(r#"{"acao": "ordem_manual", "label": "BIT", "lado": 1, "qtd": 1}"#);
    m.ok(r#"{"acao": "travar", "estrategia": "BIT"}"#);
    // com o motor fora: o WDO foi stopado (10 pts x R$ 10) e o BIT virou uma venda do operador
    m.c.posicao = [2, 0, -1];
    let la = [NaCorretora { posicao: 2, medio: 166_500.0, compras: (2, 166_500.0), vendas: (0, 0.0) },
              NaCorretora { posicao: 0, medio: 0.0, compras: (1, 5_510.0), vendas: (1, 5_500.0) },
              NaCorretora { posicao: -1, medio: 500_000.0, compras: (1, 500_000.0), vendas: (2, 500_000.0) }];
    reiniciar(&mut m, la);
    assert_eq!((m.pos(Win), m.pos(Wdo), m.pos(Bit)), (2, 0, -1));
    assert_eq!((m.vivas(Win), m.vivas(Wdo), m.vivas(Bit)), (2, 0, 0), "o stop e o alvo do WIN voltaram a' corretora");
    assert_eq!(m.n.mesas[1].realizado, -100.0, "o que fechou com o motor fora entra na conta");
    assert!((m.n.ganho[Dono::Manual as usize] - (-100.0 - 1.2 - 2.0 * 0.25)).abs() < 1e-9, "com as taxas: {:?}", m.n.ganho);
    assert_eq!((m.n.ativo_travado, m.n.aj.max_ordens_minuto), ([false, false, true], 7));
    m.vai(Win, 166_290.0);
    assert_eq!((m.pos(Win), m.vivas(Win)), (0, 0));
}

#[test]
fn a_trava_do_dia_volta_no_reinicio_e_cai_no_dia_seguinte() {
    let mut m = M::novo(10, 0, true);
    m.ok(r#"{"acao": "ordem_manual", "lado": 1, "qtd": 2}"#);
    m.vai(Win, 167_140.0);
    assert_eq!(m.n.trava, Some(Motivo::MetaDoDia));
    let la = [NaCorretora { compras: (2, 166_500.0), vendas: (2, 167_140.0), ..Default::default() }, Default::default(), Default::default()];
    reiniciar(&mut m, la);
    assert_eq!(m.n.trava, Some(Motivo::MetaDoDia));
    assert!((m.n.resultado() - 255.0).abs() < 1e-9);
    m.t += 24 * 3600 * S;
    reiniciar(&mut m, Default::default());
    assert_eq!((m.n.trava, m.n.dias.len(), m.n.resultado()), (None, 1, 0.0));
    assert!((m.n.dias[0].1 - 255.0).abs() < 1e-9, "o dia de ontem fica para a conta da semana");
}

#[test] #[cfg(feature = "ensaio")] // precisa de um sinal
fn a_conta_de_um_sinal_que_saiu_nao_passa_a_outro() {
    let mut m = M::novo(10, 0, true);
    let hoje = m.n.dia();
    let j = J::ler(&format!(r#"{{"dia": {hoje}, "donos": {{"ja_saiu": {{"ganho": 99, "ops": 3, "reprovado": true, "historia": [[1, -5000]]}},
        "{}": {{"ganho": -7, "ops": 2, "reprovado": true, "historia": [[5, 12.5]]}}, "manual": {{"ganho": 4}}}}}}"#, B.nome())).unwrap();
    let mut n = Nucleo::novo(Ajustes::default());
    let (mut k, _) = Comandos::novo(&mut n, "", true);
    estado::retomar(&mut n, &mut k, &j, m.t, Default::default(), &mut vec![], &mut m.fatos);
    let b = B as usize;
    assert_eq!((n.ganho[b], n.ganho[N_SINAIS], n.ops[b], n.reprovado[b], &n.historia[b][..]), (-7.0, 4.0, 2, true, &[(5, 12.5)][..]));
    for d in Dono::SINAIS.into_iter().filter(|d| *d != B) {
        let i = d as usize;
        assert_eq!((n.ganho[i], n.ops[i], n.reprovado[i], n.historia[i].len()), (0.0, 0, false, 0), "{}", d.nome());
    }
    // e o que se grava volta igual
    let j = estado::guardar(&n, &k, m.t);
    assert_eq!(j.get("donos").get(B.nome()).get("ops").int(), Some(2));
}

#[test] #[cfg(feature = "ensaio")] // precisa de um sinal
fn a_posicao_de_um_sinal_fecha_no_reinicio() {
    let mut m = M::novo(10, 0, true);
    m.ok(r#"{"acao": "ordem_manual", "lado": 1, "qtd": 1}"#);
    m.n.mesas[0].dono = Some(A);
    reiniciar(&mut m, [NaCorretora { posicao: 1, medio: 166_500.0, compras: (1, 166_500.0), ..Default::default() }, Default::default(), Default::default()]);
    assert_eq!((m.pos(Win), m.n.dia_vale), (0, false));
}

#[test] #[cfg(feature = "ensaio")] // precisa de um sinal
fn a_entrada_colada_no_livro_e_a_noticia() {
    let mut m = M::novo(10, 0, true);
    m.ok(r#"{"acao": "set_risco_ordens", "atributo": "colar_entrada_reais", "valor": 3}"#);
    m.evento(Evento::Topo(Win, 166_495.0, 166_500.0));
    m.ok(r#"{"acao": "ordem_manual", "lado": 1, "qtd": 1}"#);
    let limites: Vec<f64> = m.n.mesas[0].ordens().iter().map(|o| o.preco).collect();
    assert_eq!((m.pos(Win), limites), (1, vec![166_515.0]), "R$ 3 = 15 pontos alem da venda");
    m.ok(r#"{"acao": "fechar"}"#);
    m.preco[0] = 167_000.0;
    m.negocio(Win, 167_000.0);
    m.evento(Evento::Topo(Win, 166_495.0, 166_500.0));
    m.ok(r#"{"acao": "ordem_manual", "lado": 1, "qtd": 1}"#);
    m.anda(2500);
    assert_eq!((m.pos(Win), m.vivas(Win), m.n.mesas[0].livre()), (0, 0, true), "nao pegou: cancela, nao persegue");
    m.n.noticias = vec![(10 * 3600 + 120, 3), (15 * 3600, 2)];
    m.ok(r#"{"acao": "set_risco_ordens", "atributo": "noticia_bloqueio_ligado", "valor": 1}"#);
    let porque = m.n.pode_abrir(m.t, A, Win, 1);
    assert!(porque.unwrap_err().contains("noticia"));
    assert_eq!(m.n.pode_abrir(m.t, Dono::Manual, Win, 1), Ok(()), "o operador nunca e' barrado pela noticia");
    assert_eq!(m.n.pode_abrir(as_(10, 8), A, Win, 1), Ok(()));
}

#[test]
fn um_stop_abaixo_de_zero_nunca_vira_ordem_a_mercado() {
    let mut m = M::novo(10, 0, true);
    // o zero a mais: 60 mil pontos no dolar, que vale 5.500
    m.ok(r#"{"acao": "ordem_manual", "label": "WDO", "lado": 1, "qtd": 1, "stop_pts": 60000, "gain_pts": 20}"#);
    assert_eq!((m.pos(Wdo), m.vivas(Wdo)), (1, 1), "so' o alvo vai a' corretora");
    m.vai(Wdo, 5_490.0);
    assert_eq!(m.pos(Wdo), 1);
    m.ok(r#"{"acao": "manual_operacao", "label": "WDO", "stop_preco": 1}"#);
    m.anda(1500);
    assert_eq!((m.pos(Wdo), m.vivas(Wdo)), (1, 2));
}

#[test]
fn com_o_negocio_velho_quem_decide_e_o_livro() {
    let mut m = M::novo(10, 0, true);
    m.ok(r#"{"acao": "ordem_manual", "label": "BIT", "lado": 1, "qtd": 1}"#);
    m.ok(r#"{"acao": "manual_operacao", "label": "BIT", "trail_gatilho_pts": 1000, "trail_dist_pts": 500}"#);
    m.vai(Bit, 501_200.0);
    m.evento(Evento::Topo(Bit, 500_600.0, 501_220.0));
    m.anda(200);
    assert_eq!(m.pos(Bit), 1, "o negocio ainda e' novo: o livro nao decide");
    m.anda(600);
    m.evento(Evento::Topo(Bit, 500_600.0, 500_580.0));
    m.anda(200);
    assert_eq!(m.pos(Bit), 1, "livro cruzado nao decide");
    m.evento(Evento::Topo(Bit, 500_600.0, 501_220.0));
    m.anda(300);
    assert_eq!(m.pos(Bit), 0, "600 pontos abaixo do melhor: o trailing sai pelo livro");
    // o contrario: um negocio atrasado nao tira o operador de uma posicao que o livro mostra bem
    m.ok(r#"{"acao": "ordem_manual", "label": "WDO", "lado": 1, "qtd": 1}"#);
    m.ok(r#"{"acao": "set_risco_ordens", "atributo": "oco_ligado", "valor": 0}"#);
    m.ok(r#"{"acao": "manual_operacao", "label": "WDO", "stop_pts": 5}"#);
    m.anda(2000);
    m.evento(Evento::Topo(Wdo, 5_499.5, 5_500.0));
    let velho = Negocio { ms: m.t / MS - 1500, preco: 5_490.0, qtd: 1, tipo: 2, ..Default::default() };
    m.evento(Evento::Negocio(Wdo, velho));
    m.anda(200);
    assert_eq!(m.pos(Wdo), 1);
}

/// Os 67 comandos e os 43 ajustes do motor atual: cada um responde, nenhum e' "desconhecido".
#[test]
fn nenhum_nome_do_motor_atual_ficou_desconhecido() {
    let txt = std::fs::read_to_string("FUNCOES.md").unwrap();
    let (mut c, mut a, mut fora) = (0, 0, vec![]);
    let mut em_ajustes = false;
    for l in txt.lines() {
        em_ajustes |= l.contains("(`set_risco_ordens`)");
        if l.starts_with("## O que o motor faz sozinho") {
            break;
        }
        let Some(nome) = l.split('`').nth(1).filter(|_| l.starts_with("- [")) else { continue };
        let mut m = M::novo(10, 0, false);
        let r = if em_ajustes {
            a += 1;
            m.cmd(&format!(r#"{{"acao": "set_risco_ordens", "atributo": "{nome}", "ativo": "WIN", "valor": 1}}"#))
        } else {
            c += 1;
            m.cmd(&format!(r#"{{"acao": "{nome}"}}"#))
        };
        let e = r.get("erro").texto().to_lowercase();
        assert!(!e.contains("acao desconhecida") && !e.contains(&format!("'{nome}' desconhecido")), "{nome}: {r}");
        if e.contains("nao existe no rtrader: ") {
            fora.push(nome.to_string());
        }
    }
    println!("{c} comandos, {a} ajustes; sem objeto nesta versao: {fora:?}");
    assert_eq!((c, a), (67, 43));
}

#[test] #[cfg(feature = "ensaio")] // precisa de um sinal
fn a_gestao_de_risco_da_conta() {
    let mut m = M::novo(10, 0, true);
    // o sinal obedece aos 10 contratos por ativo e somados; o manual que ignora o risco nao
    let t = m.t;
    let nega = |n: &mut Nucleo, d, q| n.limites(t, d, Win, q).iter().filter(|x| !x.1).map(|x| x.0).collect::<Vec<_>>();
    assert_eq!(nega(&mut m.n, A, 11), ["contratos da conta"]);
    assert!(nega(&mut m.n, A, 10).is_empty() && nega(&mut m.n, Dono::Manual, 11).is_empty());
    m.ok(r#"{"acao": "ordem_manual", "label": "BIT", "lado": 1, "qtd": 4}"#);
    assert_eq!(nega(&mut m.n, A, 7), ["contratos da conta"], "os 4 do BIT contam na soma");
    m.ok(r#"{"acao": "set_gestao", "atributo": "limite_contratos_total", "valor": 20}"#);
    assert!(nega(&mut m.n, A, 7).is_empty());
    m.ok(r#"{"acao": "fechar", "estrategia": "BIT"}"#);

    // perdas seguidas: a terceira trava; o ganho no meio zera a conta
    m.ok(r#"{"acao": "set_gestao", "atributo": "perdas_consecutivas_max", "valor": 3}"#);
    m.n.destravar();
    for (k, dp) in [-10.0, -10.0, 50.0, -10.0, -10.0, -10.0].into_iter().enumerate() {
        assert_eq!(m.n.trava, None, "operacao {k}");
        let p = m.preco[0];
        m.ok(r#"{"acao": "ordem_manual", "lado": 1, "qtd": 1}"#);
        assert_eq!(m.pos(Win), 1);
        m.vai(Win, p + dp);
        m.ok(r#"{"acao": "fechar"}"#);
    }
    assert_eq!((m.n.trava, m.n.seguidas), (Some(Motivo::Gestao), 3));
    assert!(m.ok(r#"{"acao": "ordem_manual", "lado": 1, "qtd": 1}"#).get("na_fila").sim());
    m.ok(r#"{"acao": "destravar_tudo"}"#);
    assert_eq!((m.pos(Win), m.n.seguidas), (1, 0), "destravar da' uma folga nova");

    // a queda desde o pico: trava, mas a posicao do operador fica com ele
    m.vai(Win, m.preco[0] + 400.0);
    m.ok(r#"{"acao": "set_gestao", "atributo": "drawdown_maximo", "valor": 50}"#);
    m.vai(Win, m.preco[0] - 245.0);
    assert_eq!(m.n.trava, None);
    m.vai(Win, m.preco[0] - 5.0);
    assert_eq!((m.pos(Win), m.n.trava), (1, Some(Motivo::Gestao)));
    m.ok(r#"{"acao": "set_risco_ordens", "atributo": "manual_ignora_risco", "valor": 0}"#);
    m.ok(r#"{"acao": "destravar_tudo"}"#);
    m.vai(Win, m.preco[0]);
    assert_eq!((m.pos(Win), m.n.trava), (0, Some(Motivo::Gestao)), "obedecendo ao risco, fecha");

    // o teto em R$ da conta nao mexe na liquidacao de 2%
    m.ok(r#"{"acao": "set_gestao", "atributo": "perda_maxima_dia_global", "valor": 900}"#);
    assert_eq!(m.n.aj.pct_liquidacao, 0.02);
}

#[test]
fn com_a_corretora_mostrando_outra_posicao_nada_abre() {
    let mut m = M::novo(10, 0, true);
    let barra = |m: &mut M| {
        let t = m.t;
        m.n.limites(t, A, Win, 1).iter().filter(|x| !x.1).map(|x| x.0).collect::<Vec<_>>()
    };
    assert!(barra(&mut m).is_empty());
    m.evento(Evento::Posicao(Win, 1, 166_500.0));
    assert_eq!(barra(&mut m), ["posicao"]);
    m.evento(Evento::Posicao(Win, 0, 0.0));
    assert!(barra(&mut m).is_empty());
}

#[test]
fn o_ativo_travado_espera_e_os_outros_seguem() {
    let mut m = M::novo(10, 0, true);
    m.ok(r#"{"acao": "travar", "estrategia": "WIN"}"#);
    m.ok(r#"{"acao": "ordem_manual", "lado": 1, "qtd": 1}"#);
    m.ok(r#"{"acao": "ordem_manual", "label": "WDO", "lado": 1, "qtd": 1}"#);
    assert_eq!((m.pos(Win), m.pos(Wdo)), (0, 1));
    m.ok(r#"{"acao": "destravar", "estrategia": "WIN"}"#);
    m.vai(Win, 166_500.0);
    assert_eq!(m.pos(Win), 1, "a ordem que esperava saiu");
}

#[test]
fn com_o_override_ligado_antes_a_perda_nao_trava() {
    let mut m = M::novo(10, 0, true);
    m.ok(r#"{"acao": "override_perda", "valor": 10}"#);
    m.ok(r#"{"acao": "ordem_manual", "lado": -1, "qtd": 4}"#);
    m.vai(Win, 166_900.0);
    assert_eq!((m.pos(Win), m.n.trava), (-4, None), "R$ -320 e nada fecha");
    m.ok(r#"{"acao": "override_perda", "valor": 0}"#);
    m.vai(Win, 166_900.0);
    assert_eq!((m.pos(Win), m.n.trava), (0, Some(Motivo::PerdaDoDia)));
}

#[test]
fn as_pernas_recusadas_param_na_terceira_e_o_motor_protege() {
    let mut m = M::novo(10, 0, true);
    m.ok(r#"{"acao": "ordem_manual", "lado": 1, "qtd": 1}"#);
    m.c.jeito.recusa = 1.0;
    m.ok(r#"{"acao": "manual_operacao", "stop_pts": 200}"#);
    m.anda(20_000);
    let mandou = m.fatos.iter().filter(|f| matches!(f, Fato::Enviou { papel: rtrader::mesa::Papel::Stop, .. })).count();
    assert_eq!((mandou, m.vivas(Win)), (3, 0));
    m.c.jeito.recusa = 0.0;
    m.vai(Win, 166_305.0);
    assert_eq!(m.pos(Win), 1);
    m.vai(Win, 166_300.0);
    assert_eq!(m.pos(Win), 0, "sem perna, quem fecha e' o motor");
}

#[test]
fn a_perna_que_executa_mais_do_que_a_posicao_deixa_uma_sobra_que_se_fecha() {
    // sem a corretora falsa: a corrida e' montada na mao
    let mut n = Nucleo::novo(Ajustes::default());
    let mut k = Comandos::novo(&mut n, "", true).0;
    let (t, mut out, mut fatos, mut fora) = (as_(10, 0), vec![], vec![], vec![]);
    let foi = |q, p| Situacao { executada: q, medio: p, estado: EstadoOrdem::Executada };
    n.evento(t, &Evento::Negocio(Win, Negocio { ms: t / MS, preco: 166_500.0, qtd: 1, tipo: 2, ..Default::default() }), &mut out, &mut fatos);
    let j = J::ler(r#"{"id": "1", "comandos": [{"acao": "ordem_manual", "lado": 1, "qtd": 2, "stop_pts": 200}]}"#).unwrap();
    k.atender(&mut Mundo { n: &mut n, agora: t, out: &mut out, fatos: &mut fatos, fora: &mut fora }, &j);
    let Some(Comando::Mercado { r, .. }) = out.pop() else { panic!("{out:?}") };
    n.evento(t, &Evento::Ordem(r, foi(2, 166_500.0)), &mut out, &mut fatos);
    let Some(Comando::Stop { r: perna, qtd: 2, .. }) = out.pop() else { panic!("{out:?}") };
    // o operador vende 1 no celular, e o stop de 2 executa antes de a perna encolher
    n.evento(t + S, &Evento::Fora(Win, Lado::Venda, 1, 166_310.0), &mut out, &mut fatos);
    assert_eq!(n.mesas[0].posicao, 1);
    out.clear();
    n.evento(t + S, &Evento::Ordem(perna, foi(2, 166_300.0)), &mut out, &mut fatos);
    assert!(matches!(out[..], [Comando::Mercado { lado: Lado::Compra, qtd: 1, .. }]), "{out:?}");
    assert!(fatos.iter().any(|f| matches!(f, Fato::Saindo { motivo: Motivo::Residuo, posicao: -1, .. })));
}

#[test]
fn a_posicao_que_dormiu_nao_vira_resultado_de_hoje() {
    let mut m = M::novo(10, 0, true);
    // comprou 2 ontem a 160.000; hoje vendeu 1 e comprou 1
    m.c.posicao = [2, 0, 0];
    let la = [NaCorretora { posicao: 2, medio: 160_000.0, compras: (1, 166_000.0), vendas: (3, 166_100.0) },
              NaCorretora::default(), NaCorretora::default()];
    reiniciar(&mut m, la);
    assert!((m.n.mesas[0].realizado - 100.0 * 0.2).abs() < 1e-9, "so' o par feito hoje: {}", m.n.mesas[0].realizado);
}

/// Uma posicao comprada de 1 no WIN, do sinal `d`, com um stop na corretora.
#[cfg(feature = "ensaio")]
fn do_sinal(m: &mut M, d: Dono) {
    m.ok(r#"{"acao": "ordem_manual", "lado": 1, "qtd": 1, "stop_pts": 300}"#);
    m.n.mesas[0].dono = Some(d);
}

#[test]
fn stop_alvo_e_trailing_pelos_comandos_curtos() {
    let mut m = M::novo(10, 0, true);
    assert!(m.nao(r#"{"acao": "set_stop", "estrategia": "WIN", "valor": 100}"#).contains("nao ha' posicao"));
    m.ok(r#"{"acao": "ordem_manual", "lado": 1, "qtd": 1}"#);
    assert_eq!(m.vivas(Win), 0, "sem protecao pedida, nenhuma: a do operador e' so' a que ele manda");
    m.ok(r#"{"acao": "set_stop", "estrategia": "WIN", "valor": 100}"#);
    m.ok(r#"{"acao": "set_alvo", "estrategia": "WIN", "valor": 200}"#);
    let nv = m.ok(r#"{"acao": "listar_manual", "label": "WIN"}"#);
    assert_eq!((m.vivas(Win), nv.get("stop").num(), nv.get("alvo").num()), (2, Some(166_400.0), Some(166_700.0)));
    m.ok(r#"{"acao": "set_trailing", "estrategia": "WIN", "valor": 50}"#);
    m.vai(Win, 166_540.0);
    assert_eq!(m.ok(r#"{"acao": "listar_manual"}"#).get("stop").num(), Some(166_400.0), "ainda nao andou os 50");
    m.vai(Win, 166_600.0);
    assert_eq!(m.ok(r#"{"acao": "listar_manual"}"#).get("stop").num(), Some(166_550.0));
    m.vai(Win, 166_545.0);
    assert_eq!((m.pos(Win), m.vivas(Win)), (0, 0), "saiu no stop que andou");
    // tirar a protecao tira a ordem da corretora
    m.ok(r#"{"acao": "ordem_manual", "lado": -1, "qtd": 1, "stop_pts": 100, "gain_pts": 100}"#);
    assert_eq!(m.vivas(Win), 2);
    m.ok(r#"{"acao": "limpar_manual", "label": "WIN"}"#);
    assert_eq!((m.pos(Win), m.vivas(Win)), (-1, 0));
}

#[test] #[cfg(feature = "ensaio")] // precisa de um sinal
fn a_posicao_do_sinal_so_passa_ao_operador_se_ele_pedir() {
    let mut m = M::novo(10, 0, true);
    do_sinal(&mut m, A);
    assert!(m.nao(r#"{"acao": "adotar_posicao_manual", "label": "WIN", "pos": 1, "preco_medio": 166500}"#).contains(A.nome()));
    assert_eq!(m.n.mesas[0].dono, Some(A));
    let r = m.ok(r#"{"acao": "passar_ao_manual", "label": "WIN"}"#);
    assert_eq!((r.get("dono_anterior").texto(), m.n.mesas[0].dono, m.pos(Win)), (A.nome(), Some(Dono::Manual), 1));
    assert!(m.nao(r#"{"acao": "passar_ao_manual", "label": "WDO"}"#).contains("nao ha' posicao"));
    // com forcar, o dono registrado errado se corrige; a corretora nao recebe nada
    m.n.mesas[0].dono = Some(A);
    let antes = m.c.posicao;
    m.ok(r#"{"acao": "adotar_posicao_manual", "label": "WIN", "pos": 1, "preco_medio": 166500, "forcar": true}"#);
    assert_eq!((m.n.mesas[0].dono, m.c.posicao, m.pos(Win)), (Some(Dono::Manual), antes, 1));
    // a conta da posicao corrigida na mao: nenhuma ordem de entrada ou saida
    m.c.posicao[2] = 3;
    let r = m.ok(r#"{"acao": "ajustar_posicao", "estrategia": "BIT", "valor": 3, "atributo": 500000}"#);
    assert_eq!((r.get("pos_antes").int(), m.pos(Bit), m.n.mesas[2].medio), (Some(0), 3, 500_000.0));
    assert!(m.nao(r#"{"acao": "adotar_posicao_manual", "label": "WDO"}"#).contains("nao mostra posicao"));
}

#[test]
fn a_ordem_pelo_nome_antigo_e_com_hora() {
    let mut m = M::novo(10, 0, true);
    assert!(m.nao(r#"{"acao": "enviar_ordem", "label": "WIN", "lado": 1, "qtd": 1, "so_alvo_stop": true, "stop_pts": 100}"#).contains("exige"));
    m.ok(r#"{"acao": "enviar_ordem", "label": "WIN", "lado": 1, "qtd": 2, "stop_pts": 100, "alvo_pts": 150, "trail_ativa_pts": 80, "trail_dist_pts": 40}"#);
    let v = m.ok(r#"{"acao": "listar_manual"}"#);
    assert_eq!((m.pos(Win), m.vivas(Win)), (2, 2));
    assert_eq!((v.get("vigente").get("gain_pts").num(), v.get("vigente").get("trail_gatilho_pts").num()), (Some(150.0), Some(80.0)));
    // a que espera a hora: muda de hora, e a hora ao contrario e' recusada
    assert!(m.nao(r#"{"acao": "alterar_horario_ordem", "label": "WDO", "hora_entrada": "10:05"}"#).contains("nao ha' ordem"));
    m.ok(r#"{"acao": "ordem_manual", "label": "WDO", "lado": 1, "qtd": 1, "hora_entrada": "10:10"}"#);
    m.ok(r#"{"acao": "alterar_horario_ordem", "label": "WDO", "hora_entrada": "10:02", "hora_saida": "10:20"}"#);
    m.t = as_(10, 1);
    m.vai(Wdo, 5_500.0);
    assert_eq!(m.pos(Wdo), 0);
    m.t = as_(10, 2);
    m.vai(Wdo, 5_500.0);
    assert_eq!(m.pos(Wdo), 1);
    m.ok(r#"{"acao": "ordem_manual", "label": "BIT", "lado": 1, "qtd": 1, "hora_entrada": "11:00"}"#);
    assert!(m.nao(r#"{"acao": "alterar_horario_ordem", "label": "BIT", "hora_saida": "10:30"}"#).contains("antes"));
    m.ok(r#"{"acao": "alterar_horario_ordem", "label": "BIT", "limpar": true}"#);
    m.vai(Bit, 500_000.0);
    assert_eq!(m.pos(Bit), 1, "sem hora, sai no primeiro negocio");
    m.ok(r#"{"acao": "cancelar_ordens_ativo", "label": "BIT"}"#);
    assert!(matches!(m.fora.last(), Some(Externo::CancelarAtivo(Bit))));
}

#[test]
fn cada_destravar_solta_so_a_sua_trava() {
    let mut m = M::novo(10, 0, true);
    for (trava, solta, nao_solta) in [(Motivo::MetaDoDia, ["destravar_meta", "destravar_meta_tudo"], ["destravar_perda", "destravar_perda_tudo"]),
                                      (Motivo::PerdaDoDia, ["destravar_perda", "destravar_perda_tudo"], ["destravar_meta", "destravar_meta_tudo"])] {
        for (s, n) in solta.into_iter().zip(nao_solta) {
            m.n.trava = Some(trava);
            m.ok(&format!(r#"{{"acao": "{n}", "estrategia": "WIN"}}"#));
            assert_eq!(m.n.trava, Some(trava), "{n}");
            m.ok(&format!(r#"{{"acao": "{s}", "estrategia": "WIN"}}"#));
            assert_eq!(m.n.trava, None, "{s}");
        }
    }
    // liberar: os limites de perda dobram, so' hoje; a meta fica
    m.n.trava = Some(Motivo::PerdaDoDia);
    let (perda, meta) = (m.n.aj.pct_liquidacao, m.n.aj.meta_liquida_pct);
    assert!(m.nao(r#"{"acao": "liberar_disjuntores", "multiplicador": 1}"#).contains("> 1"));
    m.ok(r#"{"acao": "liberar_disjuntores", "multiplicador": 2}"#);
    assert_eq!((m.n.aj.pct_liquidacao, m.n.aj.meta_liquida_pct, m.n.trava), (perda * 2.0, meta, None));
    m.ok(r#"{"acao": "restaurar_regras_dia"}"#);
    assert_eq!((m.n.aj.pct_liquidacao, m.k.permanentes().as_str()), (perda, ""));
}

#[test]
fn metas_quantidades_e_listas() {
    let mut m = M::novo(10, 0, true);
    // a meta do ativo fecha e nao abre mais nele; os outros seguem
    m.ok(r#"{"acao": "set_meta", "estrategia": "WIN", "valor": 30}"#);
    m.ok(r#"{"acao": "set_risco_sinal", "sinal": "@B", "tipo": "perda_maxima_dia", "valor": 80}"#);
    if N_SINAIS > 0 {
        m.ok(r#"{"acao": "set_lote", "estrategia": "WIN", "valor": 2}"#);
    }
    assert_eq!(m.n.qtd, [2; N_SINAIS]);
    assert!(m.nao(r#"{"acao": "set_lote", "estrategia": "WDO", "valor": 2}"#).contains("propria quantidade"));
    m.ok(r#"{"acao": "set_param", "atributo": "max_ordens_minuto", "valor": 12}"#);
    assert_eq!(m.n.aj.max_ordens_minuto, 12);
    let nomes = |m: &mut M, acao: &str, campo: &str| -> Vec<String> {
        m.ok(&format!(r#"{{"acao": "{acao}"}}"#)).get(campo).lista().iter().map(|x| x.get("chave").texto().to_string()).collect()
    };
    let v = nomes(&mut m, "listar_parametros_sessao", "parametros");
    assert!(v.len() == 3 + N_SINAIS && v.iter().any(|k| *k == format!("perda_maxima_dia|{}", B.nome())) && v.iter().any(|k| k == "meta_ganho_dia|WIN"), "{v:?}");
    m.ok(r#"{"acao": "remover_risco_sinal_sessao", "sinal": "@B", "tipo": "perda_maxima_dia"}"#);
    assert_eq!(nomes(&mut m, "listar_parametros_sessao", "parametros").len(), 2 + N_SINAIS);
    m.ok(r#"{"acao": "set_risco_ordens", "atributo": "perda_max_mes", "valor": 900, "permanente": true}"#);
    assert_eq!(nomes(&mut m, "listar_overrides_permanentes", "overrides"), ["perda_max_mes"]);
    m.ok(r#"{"acao": "diagnostico_memoria"}"#);
    // um sinal novo desligado pelo nome que o MCP manda
    m.ok(r#"{"acao": "definir_parametro_agente", "nome": "sinal_ligado_@B", "valor": 0, "permanente": false}"#);
    assert_eq!(m.n.ligado.iter().filter(|x| !**x).count(), 1);
}

#[test]
fn a_meta_do_ativo_fecha_so_ele() {
    let mut m = M::novo(10, 0, true);
    m.ok(r#"{"acao": "set_risco_ordens", "atributo": "manual_ignora_risco", "valor": 0}"#);
    m.ok(r#"{"acao": "set_meta", "estrategia": "WIN", "valor": 30}"#);
    m.ok(r#"{"acao": "ordem_manual", "lado": 1, "qtd": 1}"#);
    m.ok(r#"{"acao": "ordem_manual", "label": "WDO", "lado": 1, "qtd": 1}"#);
    m.vai(Win, 166_640.0);
    assert_eq!((m.pos(Win), m.pos(Wdo)), (1, 1), "R$ 28 ainda nao e' a meta");
    m.vai(Win, 166_700.0);
    m.vai(Win, 166_700.0);
    m.ok(r#"{"acao": "ordem_manual", "lado": 1, "qtd": 1}"#);
    assert_eq!((m.pos(Win), m.pos(Wdo), m.n.trava), (0, 1, None), "o WIN fechou e nao abre; o dolar segue");
}

// ------------------------------------------------------------------------------------------------ cada ajuste muda o que diz
fn aj(m: &mut M, nome: &str, valor: f64, ativo: &str) {
    m.ok(&format!(r#"{{"acao": "set_risco_ordens", "atributo": "{nome}", "valor": {valor}, "ativo": "{ativo}"}}"#));
}
#[cfg(feature = "ensaio")]
fn barra(m: &mut M, d: Dono, a: Ativo, qtd: i64) -> String {
    m.n.pode_abrir(m.t, d, a, qtd).err().unwrap_or("livre").into()
}

#[test] #[cfg(feature = "ensaio")] // precisa de um sinal
fn o_capital_a_janela_e_o_respiro_mudam_ao_vivo() {
    let mut m = M::novo(10, 0, true);
    assert_eq!(barra(&mut m, A, Win, 2), "livre");
    aj(&mut m, "capital_alocado", 300.0, "");
    assert!(barra(&mut m, A, Win, 2).contains("margem"), "2 x R$ 155 nao cabem em R$ 300");
    assert_eq!(barra(&mut m, A, Win, 1), "livre");
    assert_eq!(m.n.nivel_perda(), Some(-6.0), "a perda do dia segue o capital: 2% de R$ 300");
    aj(&mut m, "capital_alocado", 10_000.0, "");
    aj(&mut m, "entrada_ini_hhmm", 1030.0, "WIN");
    assert!(barra(&mut m, A, Win, 1).contains("janela"));
    assert_eq!((barra(&mut m, Dono::Manual, Wdo, 1), barra(&mut m, Dono::Manual, Bit, 1)), ("livre".into(), "livre".into()));
    aj(&mut m, "entrada_ini_hhmm", 900.0, "WIN");
    // o respiro entre duas ordens do motor no mesmo ativo
    m.ok(r#"{"acao": "ordem_manual", "lado": 1, "qtd": 1}"#);
    m.ok(r#"{"acao": "fechar"}"#);
    assert!(barra(&mut m, A, Win, 1).contains("ritmo"));
    aj(&mut m, "estagionamento_min_s", 0.0, "");
    assert_eq!(barra(&mut m, A, Win, 1), "livre");
    aj(&mut m, "estagionamento_min_s", 5.0, "");
    m.anda(3000);
    assert!(barra(&mut m, A, Win, 1).contains("ritmo"), "com 5 s, 3 s ainda e' cedo");
    m.anda(2500);
    assert_eq!(barra(&mut m, A, Win, 1), "livre");
}

#[test] #[cfg(feature = "ensaio")] // precisa de um sinal
fn a_janela_da_noticia_muda_ao_vivo() {
    let mut m = M::novo(10, 0, true);
    m.n.noticias = vec![(as_(10, 20) / S - DIA / S, 3), (as_(11, 0) / S - DIA / S, 2)];
    aj(&mut m, "noticia_bloqueio_ligado", 1.0, "");
    let em = |m: &mut M, h: i64, mi: i64| m.n.pode_abrir(as_(h, mi), A, Win, 1).is_ok();
    assert_eq!((em(&mut m, 10, 14), em(&mut m, 10, 15), em(&mut m, 10, 25), em(&mut m, 10, 26)), (true, false, false, true));
    aj(&mut m, "noticia_bloqueio_antes_min", 10.0, "");
    aj(&mut m, "noticia_bloqueio_depois_min", 1.0, "");
    assert_eq!((em(&mut m, 10, 9), em(&mut m, 10, 10), em(&mut m, 10, 21), em(&mut m, 10, 22)), (true, false, false, true));
    assert!(em(&mut m, 11, 0), "a de 2 estrelas nao segura");
    aj(&mut m, "noticia_bloqueio_estrelas", 2.0, "");
    assert!(!em(&mut m, 11, 0));
}

#[test] #[cfg(feature = "ensaio")] // precisa de um sinal
fn o_lucro_aberto_entra_ou_nao_nos_limites() {
    // o limite do sinal
    let mut m = M::novo(10, 0, true);
    m.ok(r#"{"acao": "set_risco_sinal", "sinal": "@A", "tipo": "perda_maxima_dia", "valor": 20}"#);
    do_sinal(&mut m, A);
    m.vai(Win, 166_350.0); // -150 pontos = -R$ 30 abertos
    assert_eq!(barra(&mut m, A, Win, 1), "livre", "de nascenca so' conta o que ja' fechou");
    aj(&mut m, "perda_dia_inclui_flutuante", 1.0, "");
    assert!(barra(&mut m, A, Win, 1).contains("dia do sinal"));
    // o limite do ativo
    for conta in [1.0, 0.0] {
        let mut m = M::novo(10, 0, true);
        m.ok(r#"{"acao": "set_param", "atributo": "perda_maxima_dia", "ativo": "WIN", "valor": 20}"#);
        aj(&mut m, "manual_ignora_risco", 0.0, "");
        aj(&mut m, "limite_ativo_inclui_flutuante", conta, "");
        m.ok(r#"{"acao": "ordem_manual", "lado": 1, "qtd": 1}"#);
        m.vai(Win, 166_350.0);
        assert_eq!(m.pos(Win), 1 - conta as i64, "com o ajuste em {conta}");
    }
}

#[test]
fn o_aviso_antes_da_perda_do_dia_segue_o_ajuste() {
    for (pct, pontos, avisa) in [(0.8, 780.0, false), (0.8, 820.0, true), (0.5, 520.0, true), (0.5, 480.0, false)] {
        let mut m = M::novo(10, 0, true);
        aj(&mut m, "pct_alerta", pct, "");
        m.ok(r#"{"acao": "ordem_manual", "lado": 1, "qtd": 1}"#);
        m.vai(Win, 166_500.0 - pontos);
        let foi = m.fatos.iter().any(|f| matches!(f, Fato::Aviso { texto, .. } if texto.contains("perto da perda")));
        assert_eq!((foi, m.pos(Win)), (avisa, 1), "{pct} de R$ 200 com {pontos} pontos contra");
    }
}

#[test]
fn as_pernas_seguem_a_folga_as_falhas_e_a_espera() {
    let limite = |m: &M| m.n.mesas[0].ordens().iter().find(|o| o.viva()).map(|o| (o.disparo, o.preco));
    for (reais, pior) in [(None, 100.0), (Some(4.0), 20.0)] {
        let mut m = M::novo(10, 0, true);
        if let Some(r) = reais {
            aj(&mut m, "oco_folga_stop_reais", r, "");
        }
        m.ok(r#"{"acao": "ordem_manual", "lado": 1, "qtd": 1, "stop_pts": 200}"#);
        assert_eq!(limite(&m), Some((166_300.0, 166_300.0 - pior)));
    }
    let mut m = M::novo(10, 0, true);
    aj(&mut m, "oco_max_falhas", 1.0, "");
    m.ok(r#"{"acao": "ordem_manual", "lado": 1, "qtd": 1}"#);
    m.c.jeito.recusa = 1.0;
    m.ok(r#"{"acao": "manual_operacao", "stop_pts": 200}"#);
    m.anda(5_000);
    assert_eq!(m.fatos.iter().filter(|f| matches!(f, Fato::Enviou { papel: rtrader::mesa::Papel::Stop, .. })).count(), 1);
    // a corretora some com a confirmacao do cancelamento: quanto a saida espera ate' ir a mercado
    for (espera, em_1s, em_4s) in [(3.0, false, true), (0.5, true, true)] {
        let mut m = M::novo(10, 0, true);
        aj(&mut m, "oco_cancel_espera_s", espera, "");
        m.ok(r#"{"acao": "ordem_manual", "lado": 1, "qtd": 1, "stop_pts": 200}"#);
        m.c.jeito.some = 1.0;
        let saiu = |m: &M| m.fatos.iter().any(|f| matches!(f, Fato::Enviou { papel: rtrader::mesa::Papel::Saida, .. }));
        m.ok(r#"{"acao": "fechar"}"#);
        m.anda(800);
        assert_eq!(saiu(&m), em_1s, "espera de {espera} s, depois de 1 s");
        m.anda(3_000);
        assert_eq!(saiu(&m), em_4s, "espera de {espera} s, depois de 4 s");
    }
}

#[test]
fn a_protecao_das_proximas_operacoes_e_o_ajuste_pelo_nome_antigo() {
    let mut m = M::novo(10, 0, true);
    m.ok(r#"{"acao": "manual_sinal", "sinal": "manual", "stop_pts": 150}"#);
    m.ok(r#"{"acao": "ordem_manual", "lado": 1, "qtd": 1}"#);
    assert_eq!(m.n.mesas[0].ordens().iter().find(|o| o.viva()).map(|o| o.disparo), Some(166_350.0), "nasce com o stop do sinal");
    m.ok(r#"{"acao": "fechar"}"#);
    m.ok(r#"{"acao": "manual_sinal", "sinal": "manual", "stop_pts": 0}"#);
    m.ok(r#"{"acao": "ordem_manual", "lado": 1, "qtd": 1}"#);
    assert_eq!((m.pos(Win), m.vivas(Win)), (1, 0));
    m.ok(r#"{"acao": "set_global", "atributo": "perda_maxima_dia_global", "valor": 700}"#);
    assert_eq!(m.n.aj.perda_maxima_dia_global, 700.0);
    m.ok(r#"{"acao": "set_global", "atributo": "max_ordens_minuto_global", "valor": 12}"#);
    assert_eq!(m.n.aj.max_ordens_minuto, 12);
    assert!(m.nao(r#"{"acao": "set_global", "atributo": "nao_existe", "valor": 1}"#).contains("nao existe"));
}

#[test]
fn os_sinais_e_o_manual_nascem_ligados_tambem_na_segunda_subida_antes_da_abertura() {
    use rtrader::sinais::Preparo;
    let preparo = || Preparo { u: 2500.0, fechamentos: vec![168_275.0; 1020], troca: false };
    let hoje = DIA / MS / 86_400_000;
    let mut m = M::novo(8, 51, true);
    m.n = Nucleo::novo(Ajustes::default());
    m.k = Comandos::novo(&mut m.n, "margem_contrato|WDO=130\nmargem_contrato|BIT=60\n", true).0;
    m.n.preparar(hoje, preparo());
    // duas subidas antes da abertura: a primeira sai as 08:51 e a segunda entra, com o que a primeira gravou
    reiniciar(&mut m, Default::default());
    m.n.preparar(hoje, preparo());
    assert!(!m.n.comecou() && m.n.trava.is_none() && !m.n.ativo_travado.iter().any(|t| *t));
    m.t = as_(9, 3);
    m.fatos.clear();
    m.preco[0] = 166_500.0;
    m.evento(Evento::Negocio(Win, Negocio { ms: m.t / MS, preco: 166_500.0, qtd: 50, tipo: TT_LEILAO, ..Default::default() }));
    assert!(m.n.dia_vale && m.n.comecou(), "o dia vale: a fita comecou no leilao");
    assert!(!m.fatos.iter().any(|f| matches!(f, Fato::Aviso { texto, .. } if texto.contains("nao operam"))), "{:?}", m.fatos);
    m.t = as_(9, 15);
    m.vai(Win, 166_505.0);
    for d in Dono::TODOS {
        assert!(m.n.ligado[d as usize], "{}", d.nome());
        assert_eq!(m.n.pode_abrir(m.t, d, Win, 1), Ok(()), "{}", d.nome());
    }
    assert_eq!((m.n.qtd, m.n.nivel_perda(), m.n.aj.nivel_meta()), ([1; N_SINAIS], Some(-200.0), Some(250.0)));
}

#[test]
fn a_alteracao_recusada_se_repete_com_pausa_e_vale_quando_aceita() {
    let mut m = M::novo(10, 0, true);
    m.ok(r#"{"acao": "ordem_manual", "lado": 1, "qtd": 2, "stop_pts": 200}"#);
    let o = *m.n.mesas[0].vivas().next().unwrap();
    let r = o.r;
    // O stop cobre menos que a posicao, e a DLL recusa cada pedido na hora.
    m.evento(Evento::NaBolsa(r, 1, o.preco, o.disparo));
    let mut pede = 0;
    for _ in 0..1000 {
        m.t += MS / 5;
        let mut out = vec![];
        m.n.evento(m.t, &Evento::Alteracao(r, false), &mut out, &mut m.fatos);
        pede += out.iter().filter(|c| matches!(c, Comando::Alterar { .. })).count();
        assert!(m.n.urgente(), "o motor nao espera o proximo negocio para tentar de novo");
    }
    assert!((20..=41).contains(&pede), "{pede} pedidos em 200 ms");
    m.anda(300);
    assert_eq!(m.n.mesas[0].ordens().iter().find(|o| o.viva()).map(|o| o.qtd), Some(2));
}

/// O preco tocou o nivel, mas a nossa ordem ainda e' a de tras na fila da bolsa: so' o motor ve^ o negocio.
fn toca_sem_executar(m: &mut M, a: Ativo, p: f64) {
    let ev = Evento::Negocio(a, Negocio { ms: m.t / MS, preco: p, qtd: 1, ..Default::default() });
    m.evento(ev);
    m.anda(200);
}

#[test]
fn o_ganho_do_operador_sai_pela_limite_que_ja_esta_na_bolsa() {
    for (lado, s) in [(1, 1.0), (-1, -1.0)] {
        let mut m = M::novo(10, 0, true);
        m.ok(&format!(r#"{{"acao": "ordem_manual", "lado": {lado}, "qtd": 1, "gain_pts": 5}}"#));
        assert_eq!((m.pos(Win), m.vivas(Win)), (lado, 1));
        toca_sem_executar(&mut m, Win, 166_500.0 + s * 5.0);
        assert_eq!((m.pos(Win), m.vivas(Win), m.n.mesas[0].saindo()), (lado, 1, false), "a limite continua na bolsa");
        m.vai(Win, 166_500.0 + s * 5.0);
        assert_eq!((m.pos(Win), m.vivas(Win)), (0, 0));
        assert_eq!(m.n.mesas[0].realizado, 1.0, "5 pontos = R$ 1, sem as taxas");
    }
}

#[test]
fn o_ganho_que_a_bolsa_nao_executou_sai_a_mercado_se_o_preco_passa() {
    let mut m = M::novo(10, 0, true);
    m.ok(r#"{"acao": "ordem_manual", "lado": 1, "qtd": 1, "gain_pts": 5}"#);
    toca_sem_executar(&mut m, Win, 166_510.0);
    assert_eq!((m.pos(Win), m.vivas(Win)), (1, 1), "um passo alem: ainda espera a limite");
    toca_sem_executar(&mut m, Win, 166_515.0);
    assert_eq!((m.pos(Win), m.vivas(Win)), (0, 0), "dois passos alem do nivel: a limite ja' devia ter executado");
}

#[test]
fn sem_a_limite_na_bolsa_o_ganho_sai_a_mercado() {
    let mut m = M::novo(10, 0, true);
    m.ok(r#"{"acao": "set_risco_ordens", "atributo": "oco_ligado", "valor": 0}"#);
    m.ok(r#"{"acao": "ordem_manual", "lado": 1, "qtd": 1, "gain_pts": 5}"#);
    assert_eq!((m.pos(Win), m.vivas(Win)), (1, 0));
    toca_sem_executar(&mut m, Win, 166_505.0);
    assert_eq!(m.pos(Win), 0);
}

#[test]
fn o_stop_do_operador_nao_espera_a_limite_do_ganho() {
    let mut m = M::novo(10, 0, true);
    m.ok(r#"{"acao": "ordem_manual", "lado": 1, "qtd": 1, "gain_pts": 5, "stop_pts": 50}"#);
    toca_sem_executar(&mut m, Win, 166_505.0);
    assert_eq!((m.pos(Win), m.vivas(Win)), (1, 2));
    toca_sem_executar(&mut m, Win, 166_450.0);
    assert_eq!((m.pos(Win), m.vivas(Win)), (0, 0));
}

#[test]
fn a_ordem_contraria_a_limite_nunca_sai_a_mercado() {
    let mut m = M::novo(10, 0, true);
    m.ok(r#"{"acao": "ordem_manual", "lado": 1, "qtd": 2}"#);
    // igual a' posicao: fecha a limite, naquele preco
    let r = m.ok(r#"{"acao": "ordem_manual", "lado": -1, "qtd": 2, "preco_limite": 166600}"#);
    assert_eq!((r.get("na_fila").sim(), m.pos(Win), m.vivas(Win)), (false, 2, 1));
    // reduzir ou virar a limite o motor nao faz: recusa, e a posicao fica como esta'
    for q in [1, 3] {
        let erro = m.nao(&format!(r#"{{"acao": "ordem_manual", "lado": -1, "qtd": {q}, "preco_limite": 166600}}"#));
        assert!(erro.contains("a limite"), "{erro}");
        assert_eq!((m.pos(Win), m.vivas(Win)), (2, 1));
    }
    m.vai(Win, 166_600.0);
    assert_eq!((m.pos(Win), m.vivas(Win), m.n.mesas[0].realizado), (0, 0, 40.0));
}

// ------------------------------------------------------------------------------------------------ a subida antes de o WIN abrir
/// O motor subiu as 08:50 e so' o WDO e o BIT ja' negociam: o WDO abre por volta das 09:00:40 e o WIN entre 09:02:30 e 09:03:36.
fn antes_do_win(la: [NaCorretora; 3]) -> M {
    let mut n = Nucleo::novo(Ajustes::default());
    let mut k = Comandos::novo(&mut n, "", true).0;
    let t = as_(8, 50);
    estado::retomar(&mut n, &mut k, &J::Nulo, t, la, &mut vec![], &mut vec![]);
    let mut m = M { n, k, c: Corretora::nova(CALMA, 7), t: as_(9, 1), preco: [166_500.0, 5_500.0, 500_000.0], fatos: vec![], fora: vec![] };
    m.negocio(Wdo, 5_500.0);
    m
}

#[test]
fn o_que_se_fechou_antes_de_o_win_abrir_fica_na_conta_do_dia() {
    let mut m = antes_do_win(Default::default());
    m.ok(r#"{"acao": "ordem_manual", "label": "WDO", "lado": 1, "qtd": 1}"#);
    m.vai(Wdo, 5_485.0);
    m.ok(r#"{"acao": "fechar", "estrategia": "WDO"}"#);
    assert_eq!((m.pos(Wdo), m.n.mesas[1].realizado, m.n.mesas[1].contratos), (0, -150.0, 2));
    let (antes, dono) = (m.n.resultado(), m.n.ganho[Dono::Manual as usize]);
    m.t = as_(9, 3);
    m.negocio(Win, 166_500.0);
    assert_eq!((m.n.resultado(), m.n.ganho[Dono::Manual as usize]), (antes, dono), "o 1o negocio do WIN nao apaga o que ja' se fez");
    // e a perda do dia conta tudo: -152,40 mais 250 pontos de 1 contrato
    m.ok(r#"{"acao": "ordem_manual", "lado": 1, "qtd": 1}"#);
    m.vai(Win, 166_250.0);
    assert_eq!((m.pos(Win), m.n.trava), (0, Some(Motivo::PerdaDoDia)));
}

#[test]
fn a_subida_antes_de_o_win_abrir_guarda_o_que_ja_se_fez() {
    let la = [NaCorretora::default(), NaCorretora { compras: (1, 5_500.0), vendas: (1, 5_485.0), ..Default::default() }, NaCorretora::default()];
    let mut m = antes_do_win(la);
    let antes = m.n.resultado();
    assert!(antes < -150.0);
    m.t = as_(9, 3);
    m.negocio(Win, 166_500.0);
    assert_eq!(m.n.resultado(), antes);
    // e no dia seguinte comeca do zero
    m.t += 24 * 3600 * S;
    m.negocio(Win, 166_500.0);
    assert_eq!((m.n.resultado(), m.n.dias.last().map(|d| d.1)), (0.0, Some(antes)));
}

#[test]
fn a_reducao_nunca_passa_da_posicao() {
    // o operador reduz 2 de 3 e, antes de a perna encolher, ela executa 2: resta 1, e a reducao nao pode vender 2
    let mut n = Nucleo::novo(Ajustes::default());
    let mut k = Comandos::novo(&mut n, "", true).0;
    let (t, mut out, mut fatos, mut fora) = (as_(10, 0), vec![], vec![], vec![]);
    let foi = |q, p, estado| Situacao { executada: q, medio: p, estado };
    n.evento(t, &Evento::Negocio(Win, Negocio { ms: t / MS, preco: 166_500.0, qtd: 1, tipo: 2, ..Default::default() }), &mut out, &mut fatos);
    let mut manda = |n: &mut Nucleo, out: &mut Vec<Comando>, fatos: &mut Vec<Fato>, s: &str| {
        let j = J::ler(&format!(r#"{{"id": "1", "comandos": [{s}]}}"#)).unwrap();
        k.atender(&mut Mundo { n, agora: t, out, fatos, fora: &mut fora }, &j);
    };
    manda(&mut n, &mut out, &mut fatos, r#"{"acao": "ordem_manual", "lado": 1, "qtd": 3, "stop_pts": 200}"#);
    let Some(Comando::Mercado { r, .. }) = out.pop() else { panic!("{out:?}") };
    n.evento(t, &Evento::Ordem(r, foi(3, 166_500.0, EstadoOrdem::Executada)), &mut out, &mut fatos);
    let Some(Comando::Stop { r: perna, qtd: 3, .. }) = out.pop() else { panic!("{out:?}") };
    manda(&mut n, &mut out, &mut fatos, r#"{"acao": "ordem_manual", "lado": -1, "qtd": 2}"#);
    assert!(matches!(out[..], [Comando::Alterar { qtd: 1, .. }]), "a perna encolhe antes: {out:?}");
    out.clear();
    n.evento(t + S / 100, &Evento::Ordem(perna, foi(2, 166_300.0, EstadoOrdem::Viva)), &mut out, &mut fatos);
    n.evento(t + S / 100, &Evento::Ordem(perna, foi(2, 166_300.0, EstadoOrdem::Cancelada)), &mut out, &mut fatos);
    let vende: i64 = out.iter().map(|c| if let Comando::Mercado { lado: Lado::Venda, qtd, .. } = c { *qtd } else { 0 }).sum();
    assert_eq!((n.mesas[0].posicao, vende), (1, 1), "{out:?}");
}

#[test]
fn a_posicao_adotada_volta_a_ter_pernas_na_corretora() {
    let mut m = M::novo(10, 0, true);
    m.ok(r#"{"acao": "ordem_manual", "lado": 1, "qtd": 1}"#);
    m.c.jeito.recusa = 1.0;
    m.ok(r#"{"acao": "manual_operacao", "stop_pts": 200}"#);
    m.anda(2000);
    m.c.jeito.recusa = 0.0;
    m.ok(r#"{"acao": "fechar", "estrategia": "WIN"}"#);
    assert_eq!((m.pos(Win), m.vivas(Win)), (0, 0));
    m.anda(5000);
    m.c.posicao[0] = 1;
    m.evento(Evento::Fora(Win, Lado::Compra, 1, 166_500.0));
    m.ok(r#"{"acao": "manual_operacao", "stop_pts": 200}"#);
    assert_eq!((m.pos(Win), m.vivas(Win)), (1, 1), "as recusas eram da operacao de antes");
}

#[test]
fn duas_reducoes_seguidas_nunca_passam_da_posicao() {
    let mut n = Nucleo::novo(Ajustes::default());
    let mut k = Comandos::novo(&mut n, "", true).0;
    let (t, mut out, mut fatos, mut fora) = (as_(10, 0), vec![], vec![], vec![]);
    n.evento(t, &Evento::Negocio(Win, Negocio { ms: t / MS, preco: 166_500.0, qtd: 1, tipo: 2, ..Default::default() }), &mut out, &mut fatos);
    let mut manda = |n: &mut Nucleo, out: &mut Vec<Comando>, fatos: &mut Vec<Fato>, s: &str| {
        let j = J::ler(&format!(r#"{{"id": "1", "comandos": [{s}]}}"#)).unwrap();
        k.atender(&mut Mundo { n, agora: t, out, fatos, fora: &mut fora }, &j);
    };
    manda(&mut n, &mut out, &mut fatos, r#"{"acao": "ordem_manual", "lado": 1, "qtd": 3}"#);
    let Some(Comando::Mercado { r, .. }) = out.pop() else { panic!("{out:?}") };
    n.evento(t, &Evento::Ordem(r, Situacao { executada: 3, medio: 166_500.0, estado: EstadoOrdem::Executada }), &mut out, &mut fatos);
    out.clear();
    // a 2a chega antes de a 1a executar
    for _ in 0..2 {
        manda(&mut n, &mut out, &mut fatos, r#"{"acao": "ordem_manual", "lado": -1, "qtd": 2}"#);
    }
    let vende: Vec<i64> = out.iter().filter_map(|c| if let Comando::Mercado { lado: Lado::Venda, qtd, .. } = c { Some(*qtd) } else { None }).collect();
    assert_eq!(vende, [2, 1], "3 comprados: nunca mais de 3 vendidos");
}

#[test]
fn quando_o_servidor_de_ordens_volta_a_saida_e_as_pernas_vao_de_novo() {
    // 8 s sem servidor: nenhuma ordem passa
    let sem_servidor = |m: &mut M| {
        m.n.servidor_caiu();
        m.c.jeito.recusa = 1.0;
        m.ok(r#"{"acao": "manual_operacao", "stop_pts": 200, "gain_pts": 400}"#);
        m.anda(8_000);
    };
    let volta = |m: &mut M| {
        m.c.jeito.recusa = 0.0;
        let mut out = vec![];
        m.n.servidor_voltou(m.t, &mut out, &mut m.fatos);
        m.c.receber(m.t, &out, |_| false);
        // 2 s para chegar o que executou na queda, e a posicao lida depois da volta
        let (q, antes) = (m.c.posicao[0], m.vivas(Win));
        m.anda(1_900);
        assert_eq!((m.pos(Win), m.vivas(Win)), (q, antes), "ainda nao");
        m.evento(Evento::Posicao(Win, q, 166_500.0));
        m.anda(1_000);
    };
    let mut m = M::novo(10, 0, true);
    m.ok(r#"{"acao": "ordem_manual", "lado": 1, "qtd": 1}"#);
    sem_servidor(&mut m);
    assert_eq!((m.pos(Win), m.vivas(Win)), (1, 0));
    volta(&mut m);
    assert_eq!((m.pos(Win), m.vivas(Win)), (1, 2), "o stop e o alvo voltam a' corretora");
    let mut m = M::novo(10, 0, true);
    m.ok(r#"{"acao": "ordem_manual", "lado": 1, "qtd": 1}"#);
    m.n.servidor_caiu();
    m.c.jeito.recusa = 1.0;
    m.ok(r#"{"acao": "fechar", "estrategia": "WIN"}"#);
    m.anda(8_000);
    assert_eq!(m.pos(Win), 1, "a saida nao passou");
    volta(&mut m);
    assert_eq!(m.pos(Win), 0, "e nao espera o minuto da nova tentativa");
    // sem nada aberto, a volta do servidor nao manda nada
    volta(&mut m);
    assert_eq!((m.pos(Win), m.vivas(Win)), (0, 0));
}

// ------------------------------------------------------------------------------------------------ as ordens, passo a passo
/// O nucleo sem a corretora falsa: quem faz a prova decide o que a corretora diz, e quando.
struct Cru {
    n: Nucleo,
    k: Comandos,
    t: i64,
    out: Vec<Comando>,
    fatos: Vec<Fato>,
    fora: Vec<Externo>,
}

impl Cru {
    /// Comprado de 1 WIN a 166.500, com as protecoes pedidas.
    fn comprado(protecao: &str) -> Cru {
        let mut n = Nucleo::novo(Ajustes::default());
        let k = Comandos::novo(&mut n, "", true).0;
        let mut c = Cru { n, k, t: as_(10, 0), out: vec![], fatos: vec![], fora: vec![] };
        c.preco(166_500.0);
        c.cmd(&format!(r#"{{"acao": "ordem_manual", "lado": 1, "qtd": 1{protecao}}}"#));
        let r = c.mercado()[0];
        c.ordem(10, r, 1, 166_500.0, EstadoOrdem::Executada);
        c
    }
    /// Passam `ms` e acontece isto.
    fn ev(&mut self, ms: i64, e: Evento) {
        self.t += ms * MS;
        self.n.evento(self.t, &e, &mut self.out, &mut self.fatos);
    }
    fn preco(&mut self, p: f64) {
        self.ev(0, Evento::Negocio(Win, Negocio { ms: self.t / MS, preco: p, qtd: 1, tipo: 2, ..Default::default() }));
    }
    fn ordem(&mut self, ms: i64, r: Ref, executada: i64, medio: f64, estado: EstadoOrdem) {
        self.ev(ms, Evento::Ordem(r, Situacao { executada, medio, estado }));
    }
    fn cmd(&mut self, s: &str) {
        let j = J::ler(&format!(r#"{{"id": "1", "comandos": [{s}]}}"#)).unwrap();
        let mut w = Mundo { n: &mut self.n, agora: self.t, out: &mut self.out, fatos: &mut self.fatos, fora: &mut self.fora };
        self.k.atender(&mut w, &j);
    }
    /// O que saiu a mercado desde a ultima vez.
    fn mercado(&mut self) -> Vec<Ref> {
        self.out.drain(..).filter_map(|c| if let Comando::Mercado { r, .. } = c { Some(r) } else { None }).collect()
    }
    fn viva(&self, papel: Papel) -> Option<Ref> {
        self.n.mesas[0].vivas().find(|o| o.papel == papel).map(|o| o.r)
    }
}

/// A corretora mostra 1 WIN comprado hoje a 166.500.
fn um_comprado() -> [NaCorretora; 3] {
    [NaCorretora { posicao: 1, medio: 166_500.0, compras: (1, 166_500.0), ..Default::default() }, Default::default(), Default::default()]
}
/// A perna de stop viva no WIN: qual ordem e em que preco.
fn stop(m: &M) -> Option<(Ref, f64)> {
    m.n.mesas[0].vivas().find(|o| o.papel == Papel::Stop).map(|o| (o.r, o.disparo))
}
fn avisou(fatos: &[Fato], trecho: &str) -> usize {
    fatos.iter().filter(|f| matches!(f, Fato::Aviso { texto, .. } if texto.contains(trecho))).count()
}
/// Compra 1 com um trailing de 300 pontos que arma aos 300.
const TRAIL: &str = r#"{"acao": "ordem_manual", "lado": 1, "qtd": 1, "trail_gatilho_pts": 300, "trail_dist_pts": 300}"#;
/// O trailing armou no melhor preco, 167.000: o stop esta' em 166.700 e o preco voltou para 166.750.
fn trailing_armado() -> M {
    let mut m = M::novo(10, 0, true);
    m.ok(TRAIL);
    m.vai(Win, 167_000.0);
    m.anda(1_500);
    m.vai(Win, 166_750.0);
    assert_eq!((m.pos(Win), stop(&m).map(|x| x.1)), (1, Some(166_700.0)));
    m
}

#[test]
fn um_nome_de_ativo_com_acento_e_so_um_nome_errado() {
    for nome in ["opção", "até", "três"] {
        let r = std::panic::catch_unwind(|| {
            M::novo(10, 0, true).nao(&format!(r#"{{"acao": "ordem_manual", "label": "{nome}", "lado": 1, "qtd": 1}}"#))
        });
        assert!(r.is_ok_and(|e| e.contains("opera WIN, WDO e BIT")), "{nome}: a thread que decide acabou aqui");
    }
    assert_eq!((Ativo::de("WINFUT"), Ativo::de("wdog27"), Ativo::de("bi")), (Some(Win), Some(Wdo), None));
}

#[test]
fn o_limite_do_stop_cai_no_passo_do_preco() {
    for (lado, stop) in [(1, (5_490.0, 5_488.5)), (-1, (5_510.0, 5_511.5))] {
        let mut m = M::novo(10, 0, true);
        aj(&mut m, "oco_folga_stop_reais", 12.0, ""); // no dolar, 1,2 ponto; o passo e' 0,5
        m.ok(&format!(r#"{{"acao": "ordem_manual", "label": "WDO", "lado": {lado}, "qtd": 1, "stop_pts": 10}}"#));
        assert_eq!(m.n.mesas[1].vivas().next().map(|o| (o.disparo, o.preco)), Some(stop));
    }
}

#[test]
fn a_compra_do_celular_nao_apaga_o_stop_da_limite_que_espera() {
    let espera = r#"{"acao": "ordem_manual", "lado": 1, "qtd": 1, "preco_limite": 166000, "stop_pts": 200}"#;
    let mut m = M::novo(10, 0, true);
    m.ok(espera);
    m.c.posicao[0] = 1;
    m.evento(Evento::Fora(Win, Lado::Compra, 1, 166_400.0));
    m.anda(200);
    assert_eq!((m.pos(Win), stop(&m).map(|x| x.1)), (1, Some(166_200.0)), "200 pontos abaixo da compra dele");
    // a venda do celular e' outra ideia: o stop da compra nao serve a ela
    let mut m = M::novo(10, 0, true);
    m.ok(espera);
    m.c.posicao[0] = -1;
    m.evento(Evento::Fora(Win, Lado::Venda, 1, 166_400.0));
    m.anda(200);
    assert_eq!((m.pos(Win), stop(&m)), (-1, None));
}

/// O ganho de 600 executou, com o trailing armado, e a limite de aumento segue no livro a 166.000.
fn ganhou_com_a_limite_no_livro() -> M {
    let mut m = M::novo(10, 0, true);
    m.ok(r#"{"acao": "ordem_manual", "lado": 1, "qtd": 1, "gain_pts": 600, "trail_gatilho_pts": 300, "trail_dist_pts": 300}"#);
    m.ok(r#"{"acao": "ordem_manual", "lado": 1, "qtd": 1, "preco_limite": 166000}"#);
    m.vai(Win, 167_100.0);
    m.vai(Win, 166_450.0);
    assert_eq!((m.pos(Win), m.vivas(Win)), (0, 1));
    m
}

#[test]
fn a_limite_que_executa_depois_do_ganho_comeca_o_trailing_do_zero() {
    let mut m = ganhou_com_a_limite_no_livro();
    m.vai(Win, 166_000.0);
    assert_eq!(m.pos(Win), 1, "a limite executou");
    m.vai(Win, 166_005.0);
    assert_eq!(m.pos(Win), 1, "o trailing desta operacao ainda nao armou");
    m.vai(Win, 166_310.0);
    assert_eq!(stop(&m).map(|x| x.1), Some(166_010.0), "e arma quando ela ganhar os 300");
}

#[test]
fn mudar_o_alvo_nao_mexe_no_trailing_nem_no_piso_armados() {
    let alvos = [r#"{"acao": "set_alvo", "estrategia": "WIN", "valor": 900}"#, r#"{"acao": "fechar", "estrategia": "WIN", "preco_limite": 167300}"#];
    let mut m = trailing_armado();
    let antes = stop(&m);
    for s in alvos {
        m.ok(s);
        m.vai(Win, 166_750.0);
        assert_eq!(stop(&m), antes, "a mesma ordem, no mesmo preco, depois de {s}");
    }
    // a trava de R$ 40 que arma nos R$ 60
    let mut m = M::novo(10, 0, true);
    m.ok(r#"{"acao": "ordem_manual", "lado": 1, "qtd": 1, "piso_ganho_reais": 40, "piso_gatilho_reais": 60}"#);
    m.vai(Win, 166_800.0);
    m.vai(Win, 166_750.0);
    let antes = stop(&m);
    assert_eq!(antes.map(|x| x.1), Some(166_700.0));
    for s in alvos {
        m.ok(s);
        m.vai(Win, 166_750.0);
        assert_eq!(stop(&m), antes, "a trava continua na bolsa depois de {s}");
    }
}

#[test]
fn aumentar_a_posicao_nao_dispara_o_trailing_armado() {
    for protecao in ["", r#", "gain_pts": 900"#] {
        let mut m = trailing_armado();
        m.ok(&format!(r#"{{"acao": "ordem_manual", "lado": 1, "qtd": 1{protecao}}}"#));
        m.vai(Win, 166_750.0);
        assert_eq!((m.pos(Win), stop(&m).map(|x| x.1)), (2, Some(166_700.0)), "300 abaixo do melhor preco, com {protecao:?}");
    }
    // as que o `manual_sinal` deixa para as proximas operacoes nao tomam o lugar das desta
    let mut m = trailing_armado();
    m.ok(r#"{"acao": "manual_sinal", "sinal": "manual", "trail_gatilho_pts": 500, "trail_dist_pts": 500, "stop_pts": 400}"#);
    m.ok(r#"{"acao": "ordem_manual", "lado": 1, "qtd": 1}"#);
    m.vai(Win, 166_750.0);
    assert_eq!((m.pos(Win), stop(&m).map(|x| x.1)), (2, Some(166_700.0)), "o trailing desta operacao e' o de 300");
    let p = m.n.mesas[0].manual.p;
    assert_eq!((p.trail_dist_pts, p.stop_pts), (Some(300.0), Some(400.0)), "o que ela nao tinha, o do sinal completa");
}

#[test]
fn aumentar_a_posicao_deixa_a_trava_em_pontos_onde_ela_esta() {
    // 200 pontos travados = 166.700; com mais um a 166.750 o preco medio sobe, e ela continua em 166.700
    for protecao in ["", r#", "gain_pts": 900"#] {
        let mut m = M::novo(10, 0, true);
        m.ok(r#"{"acao": "ordem_manual", "lado": 1, "qtd": 1, "piso_ganho_pts": 200}"#);
        m.vai(Win, 166_750.0);
        assert_eq!(stop(&m).map(|x| x.1), Some(166_700.0));
        m.ok(&format!(r#"{{"acao": "ordem_manual", "lado": 1, "qtd": 1{protecao}}}"#));
        m.vai(Win, 166_750.0);
        assert_eq!((m.pos(Win), stop(&m).map(|x| x.1)), (2, Some(166_700.0)), "com {protecao:?}");
        m.vai(Win, 166_695.0);
        assert_eq!(m.pos(Win), 0);
    }
}

#[test]
fn o_alvo_recusado_nao_derruba_o_stop_e_tenta_de_novo_em_um_minuto() {
    let mut c = Cru::comprado(r#", "stop_pts": 200, "gain_pts": 9000"#);
    let stop = c.viva(Papel::Stop).unwrap();
    c.ordem(10, stop, 0, 0.0, EstadoOrdem::Viva);
    let mut recusas = 0;
    while let Some(alvo) = c.viva(Papel::Alvo).filter(|_| recusas < 10) {
        c.ordem(10, alvo, 0, 0.0, EstadoOrdem::Recusada);
        recusas += 1;
    }
    c.ev(100, Evento::Tempo);
    assert_eq!(recusas, 3);
    assert!(!c.out.contains(&Comando::Cancelar { r: stop }), "o stop que a bolsa ja' tinha aceitado foi cancelado");
    assert_eq!(c.viva(Papel::Stop), Some(stop));
    c.ev(50_000, Evento::Tempo);
    assert_eq!(c.viva(Papel::Alvo), None, "ainda nao passou o minuto");
    c.ev(11_000, Evento::Tempo);
    let alvo = c.viva(Papel::Alvo).expect("o ganho vai de novo");
    c.ordem(10, alvo, 0, 0.0, EstadoOrdem::Recusada);
    c.ev(100, Evento::Tempo);
    assert_eq!((c.viva(Papel::Alvo), c.viva(Papel::Stop)), (None, Some(stop)), "uma tentativa por minuto");
    c.cmd(r#"{"acao": "set_alvo", "estrategia": "WIN", "valor": 600}"#);
    assert!(c.viva(Papel::Alvo).is_some(), "o operador corrigiu o nivel: vai ja'");
}

/// Comprado de 1, com a saida recusada tres vezes: a proxima tentativa e' daqui a um minuto.
fn saida_presa() -> M {
    let mut m = M::novo(10, 0, true);
    m.ok(r#"{"acao": "ordem_manual", "lado": 1, "qtd": 1}"#);
    m.c.jeito.recusa = 1.0;
    m.ok(r#"{"acao": "fechar", "estrategia": "WIN"}"#);
    m.anda(3_000);
    m.c.jeito.recusa = 0.0;
    assert_eq!((m.pos(Win), m.n.mesas[0].saindo()), (1, true));
    m
}

#[test]
fn com_a_saida_recusada_o_operador_ainda_manda() {
    for s in [r#"{"acao": "fechar", "estrategia": "WIN"}"#, r#"{"acao": "zerar_tudo"}"#] {
        let mut m = saida_presa();
        m.ok(s);
        assert_eq!(m.pos(Win), 0, "{s} de novo fecha agora");
    }
}

#[test]
fn a_saida_que_o_leilao_recusou_vai_de_novo_quando_ele_acaba() {
    let mut m = saida_presa();
    m.evento(Evento::Leilao(Win, true));
    m.evento(Evento::Leilao(Win, false));
    m.anda(200);
    assert_eq!(m.pos(Win), 0, "o fim do leilao repete a saida");
}

#[test]
fn a_ordem_contraria_com_a_posicao_fechando_conta_o_que_ela_fecha() {
    for (qtd, fica) in [(1, 0), (3, -2)] {
        let mut m = saida_presa();
        m.ok(&format!(r#"{{"acao": "ordem_manual", "lado": -1, "qtd": {qtd}}}"#));
        m.anda(61_000);
        m.vai(Win, 166_500.0); // a entrada so' sai com negocio fresco
        assert_eq!(m.pos(Win), fica, "1 comprado e venda de {qtd}");
    }
    // a limite no preco de fechar tambem: depois do fechamento ela abriria posicao
    let mut m = saida_presa();
    m.ok(r#"{"acao": "ordem_manual", "lado": -1, "qtd": 1, "preco_limite": 166600}"#);
    m.anda(61_000);
    m.vai(Win, 166_600.0);
    assert_eq!((m.pos(Win), m.vivas(Win)), (0, 0));
}

#[test]
fn quando_a_suspensao_da_perda_acaba_a_trava_volta() {
    let perdeu = || {
        let mut m = M::novo(10, 0, true);
        m.ok(r#"{"acao": "ordem_manual", "lado": -1, "qtd": 4}"#);
        m.vai(Win, 166_750.0);
        assert_eq!((m.pos(Win), m.n.trava), (0, Some(Motivo::PerdaDoDia)));
        m.ok(r#"{"acao": "override_perda", "valor": 1}"#);
        m.ok(r#"{"acao": "ordem_manual", "lado": -1, "qtd": 1}"#);
        m.vai(Win, 166_900.0);
        assert_eq!((m.pos(Win), m.n.trava), (-1, None), "suspensa");
        m
    };
    // pela hora
    let mut m = perdeu();
    m.anda(61_000);
    m.vai(Win, 166_900.0);
    assert_eq!((m.pos(Win), m.n.trava), (0, Some(Motivo::PerdaDoDia)), "passou o minuto da suspensao");
    // zerado tambem: senao a entrada seguinte abriria so' para ser fechada
    let mut m = perdeu();
    m.ok(r#"{"acao": "fechar", "estrategia": "WIN"}"#);
    m.anda(61_000);
    assert_eq!((m.pos(Win), m.n.trava), (0, Some(Motivo::PerdaDoDia)), "sem posicao aberta");
    // pelo operador
    let mut m = perdeu();
    m.ok(r#"{"acao": "override_perda", "valor": 0}"#);
    m.vai(Win, 166_900.0);
    assert_eq!((m.pos(Win), m.n.trava), (0, Some(Motivo::PerdaDoDia)), "ele a acabou");
    // o destravar_tudo continua valendo ate' o nivel mudar
    let mut m = perdeu();
    m.anda(61_000);
    m.vai(Win, 166_900.0);
    m.ok(r#"{"acao": "destravar_tudo"}"#);
    m.vai(Win, 166_900.0);
    m.ok(r#"{"acao": "ordem_manual", "lado": 1, "qtd": 1}"#);
    m.vai(Win, 166_900.0);
    assert_eq!((m.pos(Win), m.n.trava), (1, None));
}

#[test]
fn um_reinicio_no_meio_da_suspensao_da_perda_nao_a_encurta() {
    // -R$ 200 realizados, a trava suspensa por 3 min e mais 1 vendido
    let mut m = M::novo(10, 0, true);
    m.ok(r#"{"acao": "ordem_manual", "lado": -1, "qtd": 4}"#);
    m.vai(Win, 166_750.0);
    m.ok(r#"{"acao": "override_perda", "valor": 3}"#);
    m.ok(r#"{"acao": "ordem_manual", "lado": -1, "qtd": 1}"#);
    assert_eq!((m.pos(Win), m.n.trava), (-1, None));
    let la = NaCorretora { posicao: -1, medio: 166_750.0, compras: (4, 166_750.0), vendas: (5, 166_550.0) };
    reiniciar(&mut m, [la, Default::default(), Default::default()]);
    m.vai(Win, 166_900.0);
    assert_eq!((m.pos(Win), m.n.trava), (-1, None), "ainda faltam dois minutos");
    m.anda(125_000);
    m.vai(Win, 166_900.0);
    assert_eq!((m.pos(Win), m.n.trava), (0, Some(Motivo::PerdaDoDia)), "e acaba na hora dela");
}

#[test]
fn com_o_servidor_de_ordens_fora_a_leitura_sem_posicao_nao_fecha_a_conta() {
    // a DLL tambem diz "sem posicao" antes de saber
    let mut c = Cru::comprado(r#", "stop_pts": 200"#);
    let zera = |c: &mut Cru, s: i64| {
        for _ in 0..s {
            c.ev(1_000, Evento::Posicao(Win, 0, 0.0));
        }
        (c.n.mesas[0].posicao, c.n.mesas[0].dono, c.viva(Papel::Stop).is_some())
    };
    c.ev(6_000, Evento::Posicao(Win, 1, 166_500.0));
    c.n.servidor_caiu();
    assert_eq!(zera(&mut c, 10), (1, Some(Dono::Manual), true), "com o servidor fora");
    c.n.servidor_voltou(c.t, &mut c.out, &mut c.fatos);
    assert_eq!(zera(&mut c, 4), (1, Some(Dono::Manual), true), "e nos 5 s depois da volta");
    // dai' em diante ela vale: ele zerou por um caminho que ninguem contou
    assert_eq!(zera(&mut c, 4).0, 0);
}

#[test]
fn a_execucao_que_chega_antes_da_noticia_da_volta_tambem_faz_a_saida_esperar() {
    // na queda, o stop e o ganho executaram (ninguem podia cancelar o outro), e ele fechou a sobra pelo celular
    let mut c = Cru::comprado(r#", "stop_pts": 200, "gain_pts": 200"#);
    let (stop, ganho) = (c.viva(Papel::Stop).unwrap(), c.viva(Papel::Alvo).unwrap());
    c.n.servidor_caiu();
    c.ev(30_000, Evento::Tempo);
    c.out.clear();
    // o servidor ja' voltou, e a ronda so' conta 20 ms depois dos primeiros avisos
    c.ordem(0, stop, 1, 166_300.0, EstadoOrdem::Executada);
    c.ordem(0, ganho, 1, 166_700.0, EstadoOrdem::Executada);
    assert_eq!((c.n.mesas[0].posicao, c.mercado()), (-1, vec![]), "comprou antes de saber da compra dele");
    c.ev(20, Evento::Tempo);
    c.n.servidor_voltou(c.t, &mut c.out, &mut c.fatos);
    c.ev(1_000, Evento::Fora(Win, Lado::Compra, 1, 166_650.0));
    c.ev(20_000, Evento::Tempo);
    assert_eq!((c.n.mesas[0].posicao, c.mercado()), (0, vec![]));
}

#[test]
fn o_que_ele_zerou_no_celular_e_o_stop_tambem_executou_na_queda_nao_vira_posicao_dele() {
    // ninguem podia cancelar o stop: ele vendeu, e o stop vendeu de novo. Na volta os avisos chegam espalhados, ou o dele nem chega
    for avisa in [true, false] {
        let mut c = Cru::comprado(r#", "stop_pts": 200"#);
        let stop = c.viva(Papel::Stop).unwrap();
        c.n.servidor_caiu();
        c.ev(30_000, Evento::Tempo);
        c.n.servidor_voltou(c.t, &mut c.out, &mut c.fatos);
        c.out.clear();
        c.ordem(100, stop, 1, 166_300.0, EstadoOrdem::Executada);
        if avisa {
            c.ev(1_200, Evento::Fora(Win, Lado::Venda, 1, 166_400.0));
        }
        for _ in 0..8 {
            c.ev(1_000, Evento::Posicao(Win, -1, 166_400.0));
        }
        let m = &c.n.mesas[0];
        assert_eq!((m.posicao, m.dono), (-1, None), "a sobra nao e' uma venda que ele quis (avisa: {avisa})");
        assert_eq!(c.mercado().len(), 1, "e o motor a fecha");
    }
}

#[test]
fn na_volta_sem_leitura_da_posicao_a_saida_vai_em_10_s() {
    let mut c = Cru::comprado("");
    c.cmd(r#"{"acao": "fechar", "estrategia": "WIN"}"#);
    c.n.servidor_caiu();
    let mut recusadas = 0;
    for _ in 0..50 {
        for r in c.mercado() {
            c.ordem(10, r, 0, 0.0, EstadoOrdem::Recusada);
            recusadas += 1;
        }
        c.ev(100, Evento::Tempo);
    }
    // insistir so' serviria para uma delas passar no instante da volta, antes de se saber o que executou
    assert_eq!(recusadas, 1, "com o servidor fora, a outra tentativa e' em 60 s, ou na volta dele");
    c.n.servidor_voltou(c.t, &mut c.out, &mut c.fatos);
    c.ev(9_000, Evento::Tempo);
    assert_eq!(c.mercado(), Vec::<Ref>::new(), "ninguem disse ainda qual e' a posicao");
    c.ev(1_100, Evento::Tempo);
    assert_eq!(c.mercado().len(), 1, "a saida nunca espera para sempre");
}

#[test]
fn o_trailing_e_o_piso_armados_atravessam_o_reinicio() {
    let mut m = trailing_armado();
    reiniciar(&mut m, um_comprado());
    m.vai(Win, 166_750.0);
    assert_eq!((m.pos(Win), stop(&m).map(|x| x.1)), (1, Some(166_700.0)));
    m.vai(Win, 166_695.0);
    assert_eq!((m.pos(Win), m.vivas(Win)), (0, 0));
    let mut m = M::novo(10, 0, true);
    m.ok(r#"{"acao": "ordem_manual", "lado": 1, "qtd": 1, "piso_ganho_reais": 40, "piso_gatilho_reais": 60}"#);
    m.vai(Win, 166_800.0);
    reiniciar(&mut m, um_comprado());
    m.vai(Win, 166_750.0);
    assert_eq!(stop(&m).map(|x| x.1), Some(166_700.0));
    // com o motor fora ele fechou e comprou de novo mais embaixo: o melhor preco da outra nao vale para esta
    let mut m = trailing_armado();
    let mut la = um_comprado();
    la[0] = NaCorretora { posicao: 1, medio: 166_600.0, compras: (2, 166_550.0), vendas: (1, 166_650.0) };
    reiniciar(&mut m, la);
    m.vai(Win, 166_650.0);
    assert_eq!((m.pos(Win), stop(&m)), (1, None));
    // ele ja' tinha ganho, e a limite de aumento executou com o motor fora: o trailing dela comeca do zero
    let mut m = ganhou_com_a_limite_no_livro();
    la[0] = NaCorretora { posicao: 1, medio: 166_000.0, compras: (2, 166_250.0), vendas: (1, 167_100.0) };
    m.c.posicao[0] = 1;
    reiniciar(&mut m, la);
    m.vai(Win, 166_005.0);
    assert_eq!(m.pos(Win), 1, "o melhor preco da outra operacao fechou esta");
}

#[test]
fn o_fechamento_em_curso_segue_depois_do_reinicio() {
    // a perda do dia mandou fechar e a saida nao passou
    let mut m = M::novo(10, 0, true);
    m.ok(r#"{"acao": "ordem_manual", "lado": 1, "qtd": 1}"#);
    m.c.jeito.recusa = 1.0;
    m.vai(Win, 165_490.0);
    assert_eq!((m.pos(Win), m.n.trava), (1, Some(Motivo::PerdaDoDia)));
    m.c.jeito.recusa = 0.0;
    reiniciar(&mut m, um_comprado());
    m.vai(Win, 165_490.0);
    assert_eq!((m.pos(Win), m.n.trava), (0, Some(Motivo::PerdaDoDia)));
    // o operador mandou fechar
    let mut m = saida_presa();
    reiniciar(&mut m, um_comprado());
    m.vai(Win, 166_500.0);
    assert_eq!(m.pos(Win), 0);
    // e a ordem dele que esperava a hora nao some calada
    let mut m = M::novo(10, 0, true);
    m.ok(r#"{"acao": "ordem_manual", "label": "WDO", "lado": 1, "qtd": 1, "hora_entrada": "11:00"}"#);
    m.fatos.clear();
    reiniciar(&mut m, Default::default());
    assert_eq!(avisou(&m.fatos, "se perdeu"), 1, "{:?}", m.fatos);
}

#[test]
fn o_estado_gravado_pela_versao_de_antes_continua_lido() {
    let mut m = M::novo(10, 0, true);
    m.ok(r#"{"acao": "ordem_manual", "lado": 1, "qtd": 1, "stop_pts": 200}"#);
    fn sem_os_campos_novos(j: J) -> J {
        let novos = ["sem_perda_ate_s", "melhor", "trail", "piso", "saindo", "abrindo", "esperava"];
        match j {
            J::Obj(v) => J::Obj(v.into_iter().filter(|x| !novos.contains(&x.0.as_str())).map(|(k, x)| (k, sem_os_campos_novos(x))).collect()),
            J::Lista(v) => J::Lista(v.into_iter().map(sem_os_campos_novos).collect()),
            x => x,
        }
    }
    let gravado = sem_os_campos_novos(estado::guardar(&m.n, &m.k, m.t));
    assert!(!gravado.to_string().contains("abrindo"));
    for (dono, ficam) in [("manual", (1, Some(Dono::Manual), 1)), (A.nome(), (1, Some(A), 1))] {
        let j = J::ler(&gravado.to_string().replace(r#""dono": "manual""#, &format!(r#""dono": "{dono}""#))).unwrap();
        let (mut n, mut out, mut fatos) = (Nucleo::novo(Ajustes::default()), vec![], vec![]);
        let mut k = Comandos::novo(&mut n, "", true).0;
        estado::retomar(&mut n, &mut k, &j, m.t, um_comprado(), &mut out, &mut fatos);
        let x = &n.mesas[0];
        assert_eq!((x.posicao, x.dono, x.vivas().count()), ficam, "{j:?}");
        assert_eq!(x.saindo(), dono != "manual", "a do sinal fecha; a do operador fica, com o stop dela");
    }
}

#[test] #[cfg(feature = "ensaio")] // precisa de um sinal
fn a_posicao_que_executou_na_queda_continua_de_quem_a_pediu() {
    // o motor caiu entre o envio e a execucao: o que se gravou diz posicao 0, o dono e a entrada a caminho
    let a_caminho = |dono: Option<Dono>| {
        let mut m = M::novo(10, 0, true);
        m.c.jeito.ida = (5_000, 5_000);
        m.ok(r#"{"acao": "ordem_manual", "lado": 1, "qtd": 1, "stop_pts": 200}"#);
        m.c.jeito.ida = (10, 10);
        m.n.mesas[0].dono = dono.or(m.n.mesas[0].dono);
        reiniciar(&mut m, um_comprado());
        m
    };
    let m = a_caminho(Some(A));
    assert_eq!(m.pos(Win), 0, "a do sinal fecha, como toda posicao de sinal num reinicio");
    let m = a_caminho(None);
    assert_eq!((m.pos(Win), stop(&m).map(|x| x.1)), (1, Some(166_300.0)), "a do operador volta com o stop que ele pediu");
}

#[test]
fn a_saida_que_a_corretora_diz_viva_nao_se_repete() {
    let mut c = Cru::comprado("");
    c.cmd(r#"{"acao": "fechar", "estrategia": "WIN"}"#);
    let saida = c.mercado()[0];
    // 60 s, como a ponte faz: a ordem relida a cada 250 ms, a posicao a cada 1 s
    let espera = |c: &mut Cru, s: i64| {
        let (mut outras, mut cancelou) = (vec![], false);
        for k in 0..4 * s {
            c.ev(250, Evento::Tempo);
            for r in c.n.mesas[0].vivas().map(|o| o.r).collect::<Vec<_>>() {
                c.ordem(0, r, 0, 0.0, EstadoOrdem::Viva);
            }
            if k % 4 == 0 {
                c.ev(0, Evento::Posicao(Win, 1, 166_500.0));
            }
            cancelou |= c.out.iter().any(|x| matches!(x, Comando::Cancelar { .. }));
            outras.extend(c.mercado());
        }
        (outras, cancelou)
    };
    assert_eq!(espera(&mut c, 9), (vec![], false));
    assert_eq!(espera(&mut c, 50), (vec![], true), "ela ainda pode executar: cancela, e nao manda outra por cima");
    c.ordem(10, saida, 1, 166_000.0, EstadoOrdem::Executada);
    assert_eq!(c.n.mesas[0].posicao, 0);
    // o cancelamento confirmado: ai' sim vai outra, na hora e uma so'
    let mut c = Cru::comprado("");
    c.cmd(r#"{"acao": "fechar", "estrategia": "WIN"}"#);
    let saida = c.mercado()[0];
    assert_eq!(espera(&mut c, 11), (vec![], true));
    c.ordem(10, saida, 0, 0.0, EstadoOrdem::Cancelada);
    let nova = c.mercado();
    assert_eq!(nova.len(), 1);
    c.ordem(10, nova[0], 1, 166_000.0, EstadoOrdem::Executada);
    c.ev(100, Evento::Tempo);
    assert_eq!((c.n.mesas[0].posicao, c.mercado()), (0, vec![]));
    // a que nunca chegou a' bolsa e a DLL mostra viva para sempre: em 1 min vale a posicao, e a saida segue
    let mut c = Cru::comprado("");
    c.cmd(r#"{"acao": "fechar", "estrategia": "WIN"}"#);
    c.mercado();
    assert_eq!(espera(&mut c, 59), (vec![], true));
    assert_eq!(espera(&mut c, 5).0.len(), 1, "a posicao nao fica aberta sem ninguem para a fechar");
    // no leilao, nao: ali ela espera mesmo, e as duas executariam no fim dele
    let mut c = Cru::comprado("");
    c.cmd(r#"{"acao": "fechar", "estrategia": "WIN"}"#);
    c.mercado();
    c.ev(0, Evento::Leilao(Win, true));
    assert_eq!(espera(&mut c, 180), (vec![], true));
    // a entrada tambem: dada por cancelada sem o pedido, ela seguia no livro
    let mut c = Cru::comprado("");
    c.cmd(r#"{"acao": "ordem_manual", "lado": 1, "qtd": 1}"#);
    let entrada = c.mercado()[0];
    assert_eq!(espera(&mut c, 11), (vec![], true));
    c.ordem(10, entrada, 0, 0.0, EstadoOrdem::Cancelada);
    assert_eq!((c.n.mesas[0].posicao, c.n.mesas[0].vivas().count()), (1, 0));
}

#[test]
fn na_volta_do_servidor_a_saida_espera_saber_o_que_executou_na_queda() {
    // o stop executou na bolsa durante a queda, e ninguem avisou
    let mut c = Cru::comprado(r#", "stop_pts": 200"#);
    let perna = c.viva(Papel::Stop).unwrap();
    c.ordem(10, perna, 0, 0.0, EstadoOrdem::Viva);
    c.out.clear();
    c.n.servidor_caiu();
    c.preco(166_300.0);
    for k in 0..160 {
        c.ev(50, Evento::Cancelamento(perna, false));
        if k % 20 == 0 {
            c.ev(0, Evento::Posicao(Win, 1, 166_500.0));
        }
        for r in c.mercado() {
            c.ordem(0, r, 0, 0.0, EstadoOrdem::Recusada);
        }
        c.ev(0, Evento::Tempo);
    }
    c.out.clear();
    c.n.servidor_voltou(c.t, &mut c.out, &mut c.fatos);
    assert_eq!(c.mercado(), Vec::<Ref>::new(), "vendeu antes de saber do stop");
    c.ordem(200, perna, 1, 166_300.0, EstadoOrdem::Executada);
    c.ev(5_000, Evento::Tempo);
    assert_eq!((c.n.mesas[0].posicao, c.mercado()), (0, vec![]));
}

#[test]
fn o_que_o_operador_zerou_no_celular_durante_a_queda_nao_se_vende_de_novo() {
    for avisa in [true, false] {
        let mut m = saida_presa();
        m.n.servidor_caiu();
        m.anda(5_000);
        m.c.posicao[0] = 0; // com o servidor fora, o aviso nao chega
        let mut out = vec![];
        m.n.servidor_voltou(m.t, &mut out, &mut m.fatos);
        m.c.receber(m.t, &out, |_| false);
        m.anda(1_000);
        for k in 0..10 {
            let q = m.c.posicao[0];
            m.evento(Evento::Posicao(Win, q, 0.0));
            if k == 0 && avisa {
                m.evento(Evento::Fora(Win, Lado::Venda, 1, 166_490.0));
            }
            m.anda(1_000);
        }
        assert_eq!(m.c.posicao[0], 0, "a venda do motor, em cima da dele");
        assert_eq!((m.pos(Win), m.n.mesas[0].livre()), (0, true));
    }
}

#[test]
fn a_recusa_logo_depois_da_volta_nao_gasta_as_tentativas_das_pernas() {
    // o servidor volta antes de a corretora entrar: por mais 1 s tudo e' recusado
    let mut m = M::novo(10, 0, true);
    m.ok(r#"{"acao": "ordem_manual", "lado": 1, "qtd": 1}"#);
    m.n.servidor_caiu();
    m.c.jeito.recusa = 1.0;
    m.ok(r#"{"acao": "manual_operacao", "stop_pts": 200, "gain_pts": 400}"#);
    m.anda(8_000);
    let mut out = vec![];
    m.n.servidor_voltou(m.t, &mut out, &mut m.fatos);
    m.c.receber(m.t, &out, |_| false);
    m.anda(1_000);
    m.c.jeito.recusa = 0.0;
    for _ in 0..4 {
        m.evento(Evento::Posicao(Win, 1, 166_500.0));
        m.anda(1_000);
    }
    assert_eq!((m.pos(Win), m.vivas(Win)), (1, 2), "o stop e o alvo na bolsa");
}

#[test]
fn a_corretora_que_volta_sem_o_servidor_cair_tambem_solta_a_saida() {
    // so' a corretora saiu e voltou: a saida que ela recusou nao espera o minuto
    let mut m = saida_presa();
    let volta = |m: &mut M| {
        let mut out = vec![];
        m.n.servidor_voltou(m.t, &mut out, &mut m.fatos);
        m.c.receber(m.t, &out, |_| false);
    };
    volta(&mut m);
    m.anda(1_000);
    m.evento(Evento::Posicao(Win, 1, 166_500.0));
    assert_eq!(m.pos(Win), 1, "2 s para saber o que executou enquanto ela estava fora");
    m.anda(1_200);
    assert_eq!(m.pos(Win), 0);
    // a de outra conta, com tudo certo aqui, nao segura nada
    m.ok(r#"{"acao": "ordem_manual", "lado": 1, "qtd": 1, "stop_pts": 200}"#);
    volta(&mut m);
    m.ok(r#"{"acao": "fechar", "estrategia": "WIN"}"#);
    assert_eq!((m.pos(Win), m.vivas(Win)), (0, 0));
}

#[test]
fn a_alteracao_que_a_bolsa_recusou_tarde_vai_de_novo() {
    let mut c = Cru::comprado(r#", "stop_pts": 200"#);
    let r = c.viva(Papel::Stop).unwrap();
    c.ordem(10, r, 0, 0.0, EstadoOrdem::Viva);
    let muda = |c: &mut Cru| {
        c.out.clear();
        c.cmd(r#"{"acao": "manual_operacao", "stop_pts": 100}"#);
        c.ev(1_100, Evento::Tempo);
        c.out.drain(..).filter(|x| matches!(x, Comando::Alterar { r: q, disparo, .. } if *q == r && *disparo == 166_400.0)).count()
    };
    assert_eq!(muda(&mut c), 1);
    c.ev(500, Evento::Alteracao(r, true)); // o silencio valeu como sim
    assert_eq!(muda(&mut c), 0, "nada mudou");
    let (preco, disparo) = (166_200.0, 166_300.0);
    c.ev(200, Evento::NaBolsa(r, 1, preco, disparo));
    c.ev(1_100, Evento::Tempo);
    assert!(c.out.iter().any(|x| matches!(x, Comando::Alterar { disparo, .. } if *disparo == 166_400.0)), "{:?}", c.out);
    // a que o motor ja' esta' mudando de novo espera a resposta dela
    c.out.clear();
    c.ev(10, Evento::NaBolsa(r, 1, preco, disparo));
    assert!(c.out.is_empty(), "{:?}", c.out);
    // a ordem a mercado nao tem nivel: o preco que a ficha dela mostrar nao a vira uma perna
    let mut c = Cru::comprado("");
    c.cmd(r#"{"acao": "fechar", "estrategia": "WIN"}"#);
    let saida = c.mercado()[0];
    c.ev(10, Evento::NaBolsa(saida, 1, 166_000.0, 0.0));
    assert!(c.out.is_empty(), "{:?}", c.out);
}

#[test]
fn um_negocio_com_a_hora_errada_nao_zera_nem_barra_o_ativo() {
    let mut m = M::novo(10, 0, true);
    let compra = r#"{"acao": "ordem_manual", "label": "WDO", "lado": 1, "qtd": 1}"#;
    m.ok(compra);
    m.evento(Evento::Negocio(Wdo, Negocio { ms: as_(18, 30) / MS, preco: 5_500.0, qtd: 1, tipo: 2, ..Default::default() }));
    m.vai(Wdo, 5_500.0);
    assert_eq!(m.pos(Wdo), 1, "sao 10:00: nao e' a hora de zerar");
    m.ok(compra);
    assert_eq!(m.pos(Wdo), 2, "e a entrada continua livre");
}

#[test]
fn o_leilao_que_ninguem_encerrou_acaba_com_o_pregao_correndo() {
    let mut m = M::novo(10, 0, true);
    let pode = |m: &mut M| m.n.pode_abrir(m.t, Dono::Manual, Win, 1).is_ok();
    m.evento(Evento::Leilao(Win, true));
    // o leilao de verdade: 2 minutos em que so' ha' negocio do proprio leilao
    for _ in 0..12 {
        m.anda(10_000);
        m.evento(Evento::Negocio(Win, Negocio { ms: m.t / MS, preco: 166_500.0, qtd: 1, tipo: TT_LEILAO, ..Default::default() }));
    }
    assert!(!pode(&mut m));
    // acabou, e o aviso do fim se perdeu: o pregao segue, com agressor
    for _ in 0..50 {
        m.anda(800);
        m.vai(Win, 166_500.0);
    }
    assert!(!pode(&mut m), "50 s: o aviso ainda pode chegar");
    for _ in 0..15 {
        m.anda(800);
        m.vai(Win, 166_500.0);
    }
    assert_eq!((pode(&mut m), avisou(&m.fatos, "o fim do leilao")), (true, 1));
}

#[test]
fn revisao_rajada_na_perda() {
    let mut m = M::novo(10,0,true);
    m.ok(r#"{"acao":"ordem_manual","lado":-1,"qtd":4}"#);
    m.ok(r#"{"acao":"rajada_manual","n":2,"lado":-1,"confirmar":true}"#);
    m.fatos.clear();
    m.vai(Win,166750.0);
    assert_eq!(m.n.trava, Some(Motivo::PerdaDoDia));
    assert!(!m.fatos.iter().any(|f| matches!(f,Fato::Enviou{papel:Papel::Entrada,..})), "{:?}",m.fatos);
}
#[test]
fn revisao_horario_recusado() {
    let mut m=M::novo(10,0,true);
    m.ok(r#"{"acao":"ordem_manual","lado":1,"hora_entrada":"10:02","hora_saida":"10:15"}"#);
    m.nao(r#"{"acao":"alterar_horario_ordem","hora_entrada":"10:20"}"#);
    m.anda(121000);
    assert_eq!(m.pos(Win),1,"horario original");
}
#[test]
fn revisao_limite_abaixo_do_tick() {
    let mut m=M::novo(10,0,true);
    let r=m.cmd(r#"{"acao":"ordem_manual","lado":1,"preco_limite":1}"#);
    assert_eq!(m.pos(Win),0,"{r}");
}
#[test]
fn revisao_fita_velha_livro_fresco() {
    let mut m=M::novo(10,0,true);
    m.ok(r#"{"acao":"ordem_manual","lado":-1,"qtd":4}"#);
    m.evento(Evento::Topo(Win,166495.0,166500.0));
    m.evento(Evento::Negocio(Win,Negocio {ms: (m.t-60*S)/MS,preco:166750.0,qtd:1,tipo:2,..Default::default()}));
    assert_eq!(m.n.trava,None,"{:?}",m.fatos);
}

#[test]
fn revisao_precos_explicitos_nao_viram_mercado() {
    for acao in ["ordem_manual", "enviar_ordem", "fechar"] {
        for (a, tick) in [(Win, 5.0), (Wdo, 0.5), (Bit, 20.0)] {
            let mut m = M::novo(10, 0, true);
            let nome = a.nome();
            if acao == "fechar" {
                m.ok(&format!(r#"{{"acao":"ordem_manual","label":"{nome}","lado":1,"preco_limite":null}}"#));
            }
            for lado in [-1, 1] {
                for preco in ["-1", "0", "false", "true", r#""NaN""#, r#""abc""#, &format!("{}", tick / 2.0)] {
                    if (acao, preco) == ("fechar", "0") {
                        continue; // fechar com zero e' a mercado: `fechar_com_limite_zero_ou_vazio_sai_a_mercado`
                    }
                    let antes = (m.pos(a), m.vivas(a), m.fatos.len());
                    let cmd = format!(r#"{{"acao":"{acao}","label":"{nome}","lado":{lado},"preco_limite":{preco}}}"#);
                    assert!(m.nao(&cmd).contains("preco_limite"));
                    assert_eq!((m.pos(a), m.vivas(a), m.fatos.len()), antes);
                }
            }
        }
    }
    let mut m = M::novo(10, 0, true);
    m.ok(r#"{"acao":"enviar_ordem","lado":1,"preco_limite":"166499,5"}"#);
    assert_eq!(m.n.mesas[0].vivas().next().unwrap().preco, 166_495.0);
    m.ok(r#"{"acao":"cancelar_ordem_manual"}"#);
    m.ok(r#"{"acao":"enviar_ordem","lado":-1,"preco_limite":166501}"#);
    assert_eq!(m.n.mesas[0].vivas().next().unwrap().preco, 166_505.0);
}

#[test]
fn revisao_horario_invalido_nao_limpa_a_fila() {
    let mut m = M::novo(10, 0, true);
    m.ok(r#"{"acao":"ordem_manual","lado":1,"hora_entrada":"10:02","hora_saida":"10:15","validade_min":2}"#);
    let prazos = |m: &M| {
        let o = m.n.fila[0].unwrap();
        (o.desde, o.ate, o.expira)
    };
    let antes = prazos(&m);
    m.nao(r#"{"acao":"alterar_horario_ordem","limpar":true,"hora_entrada":"10:10","hora_saida":"10:10"}"#);
    assert_eq!(prazos(&m), antes);
}

/// O livro fica assim por `ms`, com um aviso a cada 100 ms e nenhum negocio.
fn livro_fica(m: &mut M, a: Ativo, bid: f64, ask: f64, ms: i64) {
    for _ in 0..ms / 100 {
        m.evento(Evento::Topo(a, bid, ask));
        m.anda(100);
    }
}

#[test]
fn o_livro_firme_marca_o_lado_certo_e_a_conta_volta_ao_negocio() {
    for lado in [-1, 1] {
        let mut m = M::novo(10, 0, true);
        m.ok(&format!(r#"{{"acao":"ordem_manual","lado":{lado}}}"#));
        m.anda(600);
        livro_fica(&mut m, Win, 166_490.0, 166_505.0, 2_200);
        let pelo_livro = if lado == 1 { -2.0 } else { -1.0 };
        assert_eq!(m.n.mesas[0].flutuante(), pelo_livro);
        let mut n = Negocio { ms: m.t / MS - 501, preco: 166_450.0, qtd: 1, tipo: 2, ..Default::default() };
        m.evento(Evento::Negocio(Win, n));
        assert_eq!((m.n.mesas[0].ultimo, m.n.mesas[0].flutuante()), (166_450.0, pelo_livro), "um negocio velho nao desmente o livro");
        n.ms += 1; // aos 500 ms o negocio vale
        m.evento(Evento::Negocio(Win, n));
        assert_eq!(m.n.mesas[0].flutuante(), -10.0 * lado as f64);
        m.anda(1000); // livro de 1 s nao serve
        m.evento(Evento::Negocio(Win, n));
        assert_eq!(m.n.mesas[0].flutuante(), -10.0 * lado as f64);
    }
}

#[test]
fn o_livro_so_dispara_a_perda_do_dia_se_ficar_la() {
    let mut m = M::novo(10, 0, true);
    m.ok(r#"{"acao":"ordem_manual","lado":1,"qtd":4}"#);
    m.anda(600);
    livro_fica(&mut m, Win, 166_250.0, 166_255.0, 900);
    assert_eq!((m.n.trava, m.pos(Win)), (None, 4), "menos de 1 s ainda nao conta");
    livro_fica(&mut m, Win, 166_250.0, 166_255.0, 1_300);
    assert_eq!((m.n.trava, m.pos(Win)), (Some(Motivo::PerdaDoDia), 0), "a perda de verdade fecha, sem esperar um negocio");
}

#[test]
fn um_livro_aberto_nao_mexe_na_conta() {
    let mut m = M::novo(10, 0, true);
    m.ok(r#"{"acao":"ordem_manual","label":"WDO","lado":1,"qtd":5}"#);
    m.anda(600);
    // a melhor compra some: 4 pontos abaixo sao R$ 200, e ninguem negociou la'
    livro_fica(&mut m, Wdo, 5_496.0, 5_500.5, 3_000);
    assert_eq!((m.n.trava, m.pos(Wdo)), (None, 5));
}

#[test]
fn um_instante_de_livro_fora_do_lugar_nao_trava_a_conta() {
    // contra (a perda do dia) e a favor (a meta), com o spread normal
    for bid in [5_490.0, 5_510.0] {
        let mut m = M::novo(10, 0, true);
        m.ok(r#"{"acao":"ordem_manual","label":"WDO","lado":1,"qtd":5}"#);
        m.anda(600);
        for antes in [1_000, 1_200, 1_900] {
            livro_fica(&mut m, Wdo, 5_499.5, 5_500.0, antes);
            m.evento(Evento::Topo(Wdo, bid, bid + 0.5));
            m.anda(20);
        }
        livro_fica(&mut m, Wdo, 5_499.5, 5_500.0, 1_200);
        assert_eq!((m.n.trava, m.pos(Wdo)), (None, 5), "compra em {bid}");
    }
}

#[test]
fn a_posicao_nova_nao_herda_o_livro_da_anterior() {
    let mut m = M::novo(10, 0, true);
    m.ok(r#"{"acao":"ordem_manual","lado":1}"#);
    m.anda(600);
    livro_fica(&mut m, Win, 166_400.0, 166_405.0, 2_200);
    assert_eq!(m.n.mesas[0].flutuante(), -20.0);
    m.ok(r#"{"acao":"fechar"}"#);
    m.ok(r#"{"acao":"ordem_manual","lado":-1}"#);
    assert_eq!((m.pos(Win), m.n.mesas[0].flutuante()), (-1, 0.0), "entrou no preco do ultimo negocio");
}

#[test]
fn fechar_com_limite_zero_ou_vazio_sai_a_mercado() {
    for p in ["null", "0", r#""""#, r#"" ""#, r#""0""#] {
        let mut m = M::novo(10, 0, true);
        m.ok(r#"{"acao":"ordem_manual","lado":1,"stop_pts":200}"#);
        m.ok(&format!(r#"{{"acao":"fechar","estrategia":"winfut","preco_limite":{p}}}"#));
        assert_eq!((m.pos(Win), m.vivas(Win)), (0, 0), "preco_limite {p}");
    }
}

#[test]
fn revisao_finais_vencem_individualmente_sem_ocultar_perna_viva() {
    let mut c = Cru::comprado(r#", "stop_pts": 200, "gain_pts": 200"#);
    let entrada = c.n.mesas[0].ordens()[0].r;
    let stop = c.viva(Papel::Stop).unwrap();
    let ganho = c.viva(Papel::Alvo).unwrap();
    c.ordem(1000, ganho, 0, 0.0, EstadoOrdem::Cancelada);
    c.ev(58_999, Evento::Tempo);
    let existe = |c: &Cru, r| c.n.mesas[0].ordens().iter().any(|o| o.r == r);
    assert!(existe(&c, entrada));
    c.ev(1, Evento::Tempo);
    assert!(!existe(&c, entrada) && existe(&c, ganho));
    c.ev(1000, Evento::Tempo);
    assert!(!existe(&c, ganho));
    assert_eq!(c.viva(Papel::Stop), Some(stop));
}

#[test]
fn revisao_execucao_tardia_no_prefixo_final_conta_uma_vez() {
    let mut c = Cru::comprado(r#", "stop_pts": 200"#);
    let stop = c.viva(Papel::Stop).unwrap();
    c.ordem(1, stop, 0, 0.0, EstadoOrdem::Cancelada);
    assert!(c.n.mesas[0].vivas().next().is_none());
    for _ in 0..2 {
        c.ordem(1, stop, 1, 166_300.0, EstadoOrdem::Executada);
        assert_eq!(c.n.mesas[0].posicao, 0);
        assert!(c.mercado().is_empty());
    }
}

#[test]
#[cfg(feature = "ensaio")]
fn o_programa_de_ensaio_nao_sobe_o_motor() {
    // um argumento que nao existe: mesmo sem a recusa, nada sobe
    let r = std::process::Command::new(env!("CARGO_BIN_EXE_rtrader")).args(["motor", "--prova"]).output().unwrap();
    let erro = String::from_utf8_lossy(&r.stderr).into_owned();
    assert_eq!(r.status.code(), Some(2));
    assert!(erro.contains("ensaio") && !erro.contains("uso:"), "{erro}");
}

/// O programa que opera: nenhum sinal, so' o manual.
#[cfg(not(feature = "ensaio"))]
mod limpo {
    use super::*;

    fn avisos(m: &M) -> Vec<&str> {
        m.fatos.iter().filter_map(|f| if let Fato::Aviso { texto, .. } = f { Some(&texto[..]) } else { None }).collect()
    }

    #[test]
    fn o_programa_que_opera_nao_tem_sinal() {
        assert_eq!((N_SINAIS, rtrader::slots::lista(), rtrader::slots::ENSAIO, Dono::TODOS), (0, String::new(), false, [Dono::Manual]));
        let r = std::process::Command::new(env!("CARGO_BIN_EXE_rtrader")).arg("slots").output().unwrap();
        assert!(r.status.success() && r.stdout.is_empty(), "{r:?}");
        let m = M::novo(10, 0, true);
        assert_eq!(rtrader::retrato::Vista::de(&m.n, 0).sinais(), "nenhum");
    }

    #[test]
    fn pedir_um_sinal_que_saiu_da_erro_e_nao_muda_nada() {
        let mut m = M::novo(10, 0, true);
        for c in [
            r#"{"acao": "definir_parametro_agente", "nome": "sinal_ligado_antigo1", "valor": true, "permanente": true}"#,
            r#"{"acao": "definir_parametro_agente", "nome": "sinal_ligado_antigo2", "valor": false, "permanente": true}"#,
            r#"{"acao": "definir_parametro_agente", "nome": "antigo2_hora_fim", "valor": "12:00", "permanente": true}"#,
            r#"{"acao": "set_qtd_sinal", "sinal": "antigo1", "multiplicador": 2, "permanente": true}"#,
            r#"{"acao": "set_qtd_sinal", "sinal": "todos", "multiplicador": 2, "permanente": true}"#,
            r#"{"acao": "set_qtd_sinal", "multiplicador": 2, "permanente": true}"#,
            r#"{"acao": "set_lote", "estrategia": "WIN", "valor": 2}"#,
            r#"{"acao": "set_risco_sinal", "sinal": "antigo1", "tipo": "perda_maxima_dia", "valor": 80}"#,
        ] {
            let e = m.nao(c);
            assert!(!e.is_empty() && !e.contains("acao desconhecida"), "{c}: {e}");
        }
        assert_eq!((m.k.permanentes().as_str(), m.n.ligado), ("", [true]));
        assert_eq!(m.ok(r#"{"acao": "listar_regras_alteradas"}"#).get("total_alteradas").int(), Some(0));
    }

    #[test]
    fn o_dia_sem_preparo_nao_avisa_de_sinal() {
        // no meio do pregao, sem leilao
        let mut m = M::novo(10, 0, true);
        assert!(!m.n.dia_vale && avisos(&m).is_empty(), "{:?}", avisos(&m));
        let dia = m.n.dia();
        m.n.dia_perdido(dia, &mut m.fatos);
        // desde o leilao, sem o preparo; depois faltam 10 min da fita
        let mut m = M::novo(9, 1, true);
        assert!(m.n.dia_vale && !m.n.preparo().pronto());
        m.t = as_(9, 11);
        for _ in 0..8 {
            m.vai(Win, 166_500.0);
        }
        m.n.conferir_a_fita(&mut m.fatos);
        assert!(!m.n.dia_vale, "o pregao com um buraco nao entra na historia");
        assert!(avisos(&m).is_empty(), "{:?}", avisos(&m));
    }

    #[test]
    fn a_posicao_de_um_sinal_que_saiu_fecha_no_reinicio() {
        let mut m = M::novo(10, 0, true);
        m.ok(r#"{"acao": "ordem_manual", "lado": 1, "qtd": 1}"#);
        for (dono, fica) in [("antigo1a05", false), ("antigo2", false), ("manual", true)] {
            let j = estado::guardar(&m.n, &m.k, m.t).to_string();
            assert!(j.contains(r#""dono": "manual""#), "{j}");
            let j = J::ler(&j.replace(r#""dono": "manual""#, &format!(r#""dono": "{dono}""#))).unwrap();
            let la = [NaCorretora { posicao: 1, medio: 166_500.0, compras: (1, 166_500.0), ..Default::default() }, Default::default(), Default::default()];
            let mut n = Nucleo::novo(Ajustes::default());
            let mut k = Comandos::novo(&mut n, "", true).0;
            estado::retomar(&mut n, &mut k, &j, m.t, la, &mut vec![], &mut vec![]);
            assert_eq!((n.mesas[0].posicao, n.mesas[0].saindo()), (1, !fica), "{dono}");
        }
    }

    #[test]
    fn o_que_a_1_1_3_gravou_continua_lido() {
        // os ajustes permanentes, com o de um sinal que saiu
        let mut n = Nucleo::novo(Ajustes::default());
        let (mut k, ruins) = Comandos::novo(&mut n, "margem_contrato|BIT=60\nmargem_contrato|WDO=130\nsinal_ligado|antigo2=0\n", true);
        assert_eq!((ruins.len(), &n.aj.margem_contrato[1..]), (1, &[130.0, 60.0][..]), "{ruins:?}");
        assert!(ruins[0].contains("antigo2"), "{ruins:?}");
        // o estado do dia: a conta do manual volta, a dos sinais fica de fora, e o resultado do dia e' o da corretora
        let t = as_(10, 0);
        let hoje = rtrader::relogio::dia_de(t / MS);
        let j = J::ler(&format!(r#"{{"dia": {hoje}, "comecou": true, "dias": [[{}, 10.0]], "donos": {{"antigo2": {{"ganho": -12, "ops": 1, "reprovado": false,
            "historia": [[1, -5]]}}, "antigo1a05": {{"ganho": -24, "ops": 2, "reprovado": true, "historia": [[1, 7]]}}, "manual": {{"ganho": 4}}}}}}"#, hoje - 1)).unwrap();
        let la = [NaCorretora { compras: (1, 166_500.0), vendas: (1, 166_400.0), ..Default::default() }, Default::default(), Default::default()];
        estado::retomar(&mut n, &mut k, &j, t, la, &mut vec![], &mut vec![]);
        assert_eq!((n.ganho, n.dias.len(), n.contas_de), ([4.0], 1, hoje));
        assert!((n.resultado() - (-20.0 - n.aj.custo[0] * 2.0)).abs() < 1e-9, "{}", n.resultado());
    }
}

// ------------------------------------------------------------------------------------------------ a perda da semana e do mes
/// Terca, 15/12, antes de o WIN abrir: `antes` = ha' quantos dias foi a perda de R$ 250.
fn antes_do_win_com_perda(antes: i64) -> M {
    let mut n = Nucleo::novo(Ajustes::default());
    let mut k = Comandos::novo(&mut n, "", true).0;
    let t = as_(24 + 8, 50);
    let hoje = rtrader::relogio::dia_de(t / MS);
    let gravado = J::ler(&format!(r#"{{"dia": {}, "dias": [[{}, -250.0]]}}"#, hoje - 1, hoje - antes)).unwrap();
    estado::retomar(&mut n, &mut k, &gravado, t, Default::default(), &mut vec![], &mut vec![]);
    let mut m = M { n, k, c: Corretora::nova(CALMA, 7), t: as_(24 + 9, 1), preco: [166_500.0, 5_500.0, 500_000.0], fatos: vec![], fora: vec![] };
    m.negocio(Wdo, 5_500.0);
    m
}

#[test]
fn a_perda_da_semana_e_a_do_mes_valem_antes_de_o_win_abrir() {
    // a segunda e' da mesma semana; a sexta, 11/12, so' do mesmo mes; 30/11, de nenhum dos dois
    for (nome, antes, conta) in [("perda_max_semana", 1, true), ("perda_max_semana", 4, false), ("perda_max_mes", 4, true), ("perda_max_mes", 15, false)] {
        let mut m = antes_do_win_com_perda(antes);
        m.ok(&format!(r#"{{"acao": "set_risco_ordens", "atributo": "{nome}", "valor": 300}}"#));
        m.ok(r#"{"acao": "ordem_manual", "label": "WDO", "lado": 1, "qtd": 1}"#);
        assert_eq!(m.pos(Wdo), 1);
        m.vai(Wdo, 5_494.0); // -60 e as taxas: com os -250, passa de -300
        let esperado = if conta { (0, Some(Motivo::PerdaDoDia)) } else { (1, None) };
        assert_eq!((m.pos(Wdo), m.n.trava), esperado, "{nome}, perda de {antes} dias atras");
    }
}

/// Um negocio do WIN que chega `atraso` ms depois da hora dele.
fn atrasado(m: &mut M, atraso: i64) {
    m.c.negocio(m.t, Win, m.preco[0]);
    m.evento(Evento::Negocio(Win, Negocio { ms: m.t / MS - atraso, preco: m.preco[0], qtd: 1, tipo: 2, ..Default::default() }));
    m.anda(5);
}

#[test]
fn a_rajada_espera_o_preco_atual() {
    let mut m = M::novo(10, 0, true);
    m.anda(5_000);
    m.ok(r#"{"acao": "rajada_manual", "n": 6, "lado": 1, "confirmar": true}"#);
    for _ in 0..100 {
        atrasado(&mut m, 2_000);
    }
    assert_eq!((m.pos(Win), m.n.mesas[0].exposicao()), (0, 0), "nenhuma ordem com o preco de 2 s atras");
    assert_eq!(avisou(&m.fatos, "preco atual"), 1, "um aviso por episodio");
    for _ in 0..3 {
        m.vai(Win, 166_500.0);
    }
    assert_eq!(m.pos(Win), 3, "uma por negocio, sem compensar os que passaram");
    // um que chega fora de ordem, mais antigo que outro ja' visto, tambem nao abre
    atrasado(&mut m, 300);
    m.anda(200);
    assert_eq!((m.pos(Win), avisou(&m.fatos, "preco atual")), (3, 2), "outro episodio, outro aviso");
    // meio segundo ainda e' o preco de agora
    m.anda(1_000);
    atrasado(&mut m, 500);
    m.anda(200);
    assert_eq!(m.pos(Win), 4);
    // o prazo vence tambem com os negocios atrasados
    m.t += 31 * 60 * S;
    atrasado(&mut m, 2_000);
    assert!(m.n.rajada[0].is_none() && avisou(&m.fatos, "rajada parou antes do fim") == 1);
}

#[test]
fn a_rajada_alternada_fecha_mesmo_no_atraso_e_nao_abre_outra() {
    let mut m = M::novo(10, 0, true);
    m.ok(r#"{"acao": "rajada_manual", "n": 9, "lado": 1, "alternar": true, "confirmar": true}"#);
    m.vai(Win, 166_500.0);
    assert_eq!(m.pos(Win), 1);
    m.anda(5_000);
    for _ in 0..50 {
        atrasado(&mut m, 2_000);
        m.anda(100);
    }
    assert_eq!((m.pos(Win), m.n.rajada[0].map(|j| j.feitas)), (0, Some(2)), "a que fecha nunca espera; a seguinte espera");
}

/// Comprado de 1 com o stop na corretora, ha' 5 s: a leitura da posicao ja' vale contra a nossa.
fn comprado_ha_5_s() -> (Cru, Ref) {
    let mut c = Cru::comprado(r#", "stop_pts": 300"#);
    c.ev(5_000, Evento::Tempo);
    let stop = c.viva(Papel::Stop).unwrap();
    c.ordem(0, stop, 0, 0.0, EstadoOrdem::Viva);
    c.out.clear();
    (c, stop)
}

#[test]
fn o_que_a_corretora_ja_mostra_fechado_nao_se_vende_de_novo() {
    // a leitura chega antes do `fechar` ou enquanto o stop se cancela; o aviso da execucao de fora, 320 ms depois
    for antes in [true, false] {
        let (mut c, stop) = comprado_ha_5_s();
        if antes {
            c.ev(0, Evento::Posicao(Win, 0, 0.0));
        }
        c.cmd(r#"{"acao": "fechar"}"#);
        assert!(c.out.contains(&Comando::Cancelar { r: stop }), "o stop sai na hora");
        if !antes {
            c.ev(5, Evento::Posicao(Win, 0, 0.0));
        }
        c.ordem(15, stop, 0, 0.0, EstadoOrdem::Cancelada);
        for _ in 0..30 {
            c.ev(10, Evento::Tempo);
        }
        assert!(c.mercado().is_empty(), "leitura antes do fechar: {antes}");
        c.ev(5, Evento::Fora(Win, Lado::Venda, 1, 166_480.0));
        c.ev(10, Evento::Tempo);
        assert!(c.mercado().is_empty() && c.n.mesas[0].livre());
    }
}

#[test]
fn a_saida_so_espera_enquanto_a_leitura_vale() {
    // ninguem explica: a leitura firme (1,5 s) fecha a conta, sem ordem
    let (mut c, stop) = comprado_ha_5_s();
    c.ev(0, Evento::Posicao(Win, 0, 0.0));
    c.cmd(r#"{"acao": "fechar"}"#);
    c.ordem(10, stop, 0, 0.0, EstadoOrdem::Cancelada);
    for _ in 0..4 {
        c.ev(500, Evento::Posicao(Win, 0, 0.0));
    }
    assert!(c.mercado().is_empty() && c.n.mesas[0].livre());
    // as leituras param: em 3 s a saida vai
    let (mut c, stop) = comprado_ha_5_s();
    c.ev(0, Evento::Posicao(Win, 0, 0.0));
    c.cmd(r#"{"acao": "fechar"}"#);
    c.ordem(10, stop, 0, 0.0, EstadoOrdem::Cancelada);
    c.ev(2_900, Evento::Tempo);
    assert!(c.mercado().is_empty());
    c.ev(100, Evento::Tempo);
    assert_eq!(c.mercado().len(), 1);
}

#[test]
fn a_leitura_que_nao_diz_menos_nao_segura_a_saida() {
    // a corretora mostra mais (ele comprou outra no celular): a nossa sai ja'
    let (mut c, stop) = comprado_ha_5_s();
    c.ev(0, Evento::Posicao(Win, 2, 166_500.0));
    c.cmd(r#"{"acao": "fechar"}"#);
    c.ordem(10, stop, 0, 0.0, EstadoOrdem::Cancelada);
    assert_eq!(c.mercado().len(), 1);
    // logo depois de uma execucao nossa a leitura anda atras: nao vale
    let mut c = Cru::comprado("");
    c.ev(1_000, Evento::Posicao(Win, 0, 0.0));
    c.cmd(r#"{"acao": "fechar"}"#);
    c.ev(5, Evento::Tempo);
    assert_eq!(c.mercado().len(), 1);
}

#[test]
fn o_stop_que_nao_diminui_se_cancela_antes_da_reducao() {
    let mut m = M::novo(10, 0, true);
    m.ok(r#"{"acao": "ordem_manual", "lado": 1, "qtd": 3, "stop_pts": 300}"#);
    m.anda(2_000);
    let mut c = Cru { n: m.n, k: m.k, t: m.t, out: vec![], fatos: vec![], fora: vec![] };
    let stop = c.viva(Papel::Stop).unwrap();
    c.cmd(r#"{"acao": "ordem_manual", "lado": -1, "qtd": 2}"#);
    let pediu = |c: &Cru| c.out.iter().filter(|x| matches!(x, Comando::Alterar { r, qtd: 1, .. } if *r == stop)).count();
    assert_eq!(pediu(&c), 1);
    for _ in 0..29 {
        c.ev(100, Evento::Tempo);
    }
    assert!(pediu(&c) >= 2 && !c.out.contains(&Comando::Cancelar { r: stop }), "repete o pedido enquanto ninguem confirma");
    assert!(c.mercado().is_empty(), "e nada sai a mercado");
    c.ev(100, Evento::Tempo);
    assert!(c.out.contains(&Comando::Cancelar { r: stop }) && avisou(&c.fatos, "nao confirmou a perna menor") == 1);
    assert!(c.mercado().is_empty(), "o de 3 ainda pode executar");
    c.ordem(10, stop, 0, 0.0, EstadoOrdem::Cancelada);
    let saiu: Vec<i64> = c.out.iter().filter_map(|x| if let Comando::Mercado { qtd, lado: Lado::Venda, .. } = x { Some(*qtd) } else { None }).collect();
    assert_eq!(saiu, [2]);
    assert!(c.out.iter().any(|x| matches!(x, Comando::Stop { qtd: 1, .. })), "e outro stop, do que fica");
}

#[test]
fn alterar_ordem_com_quantidade_zero_ou_negativa_da_erro_na_hora() {
    let mut m = M::novo(10, 0, true);
    for q in [0, -2] {
        assert!(m.nao(&format!(r#"{{"acao": "alterar_ordem", "order_id": "88", "qtd": {q}}}"#)).contains("qtd"));
    }
    assert!(m.fora.is_empty());
    m.ok(r#"{"acao": "alterar_ordem", "order_id": "88", "qtd": 2}"#);
    assert_eq!(m.fora.len(), 1);
}

/// O motor caiu com o trailing armado e subiu com a corretora mostrando zero: ela ainda nao carregou.
fn subiu_sem_ver_a_posicao() -> M {
    let mut m = trailing_armado();
    m.fatos.clear();
    reiniciar(&mut m, Default::default());
    assert_eq!((m.n.mesas[0].posicao, avisou(&m.fatos, "ainda nao mostra")), (0, 1));
    m
}
/// A corretora mostra esta posicao no WIN por 2 s.
fn mostra(m: &mut M, q: i64) {
    for _ in 0..5 {
        m.evento(Evento::Posicao(Win, q, 166_500.0));
        m.anda(500);
    }
}

#[test]
fn a_posicao_que_aparece_tarde_volta_com_o_dono_e_as_protecoes() {
    let mut m = subiu_sem_ver_a_posicao();
    mostra(&mut m, 0);
    m.evento(Evento::Posicao(Win, 1, 166_500.0));
    assert_eq!((m.n.mesas[0].posicao, m.n.mesas[0].dono, m.n.mesas[0].contratos), (1, Some(Dono::Manual), 1), "na primeira leitura, e conta uma vez");
    m.anda(200);
    m.vai(Win, 166_750.0);
    assert_eq!((m.pos(Win), stop(&m).map(|x| x.1)), (1, Some(166_700.0)), "o trailing continua onde estava");
    m.vai(Win, 166_695.0);
    assert_eq!((m.pos(Win), m.vivas(Win)), (0, 0));
}

#[test]
fn o_que_ficou_guardado_atravessa_outra_subida() {
    let mut m = subiu_sem_ver_a_posicao();
    reiniciar(&mut m, um_comprado());
    m.vai(Win, 166_750.0);
    assert_eq!((m.pos(Win), stop(&m).map(|x| x.1)), (1, Some(166_700.0)));
}

#[test]
fn a_saida_em_curso_segue_quando_a_posicao_aparece_tarde() {
    let mut m = saida_presa();
    reiniciar(&mut m, Default::default());
    assert_eq!(m.n.mesas[0].posicao, 0);
    m.evento(Evento::Posicao(Win, 1, 166_500.0));
    m.vai(Win, 166_500.0);
    assert_eq!(m.pos(Win), 0);
}

#[test]
fn a_de_um_sinal_que_aparece_tarde_fecha() {
    if N_SINAIS == 0 {
        return;
    }
    let mut m = M::novo(10, 0, true);
    m.ok(r#"{"acao": "ordem_manual", "lado": 1, "qtd": 1}"#);
    m.n.mesas[0].dono = Some(A);
    reiniciar(&mut m, Default::default());
    m.evento(Evento::Posicao(Win, 1, 166_500.0));
    m.vai(Win, 166_500.0);
    assert_eq!(m.pos(Win), 0);
}

#[test]
fn o_guardado_so_vale_para_a_mesma_posicao_e_por_10_min() {
    // do outro lado: e' outra, do operador, sem as protecoes desta
    let mut m = subiu_sem_ver_a_posicao();
    m.c.posicao[0] = -1;
    mostra(&mut m, -1);
    assert_eq!((m.pos(Win), m.n.mesas[0].dono, stop(&m)), (-1, Some(Dono::Manual), None));
    // passaram 10 min
    let mut m = subiu_sem_ver_a_posicao();
    m.t += 601 * S;
    m.anda(1_000);
    assert_eq!(avisou(&m.fatos, "nao apareceu em 10 min"), 1);
    m.negocio(Win, 166_750.0);
    mostra(&mut m, 1);
    assert_eq!((m.pos(Win), stop(&m)), (1, None));
    // fechou de verdade com o motor fora: nada se guarda
    let mut m = trailing_armado();
    m.fatos.clear();
    m.c.posicao[0] = 0;
    reiniciar(&mut m, [NaCorretora { compras: (1, 166_500.0), vendas: (1, 166_700.0), ..Default::default() }, Default::default(), Default::default()]);
    assert_eq!((m.pos(Win), avisou(&m.fatos, "ainda nao mostra")), (0, 0));
}

#[test]
fn o_operador_fecha_no_celular_a_posicao_que_o_motor_ainda_nao_ve() {
    let mut m = subiu_sem_ver_a_posicao();
    m.c.posicao[0] = 0;
    m.evento(Evento::Fora(Win, Lado::Venda, 1, 166_600.0));
    m.anda(500);
    assert_eq!((m.pos(Win), m.vivas(Win), m.n.mesas[0].livre()), (0, 0, true), "nao e' uma venda nova");
    assert!((m.n.mesas[0].realizado - 20.0).abs() < 1e-9, "{}", m.n.mesas[0].realizado);
}

/// O motor caiu com 1 WIN e o stop na bolsa; na subida o cancelamento do stop ainda nao se confirmou.
fn com_o_stop_de_antes(qtd: i64, executada: i64, la: [NaCorretora; 3]) -> (Cru, Ref) {
    let mut m = M::novo(10, 0, true);
    m.ok(&format!(r#"{{"acao": "ordem_manual", "lado": 1, "qtd": {qtd}, "stop_pts": 200}}"#));
    let gravado = J::ler(&estado::guardar(&m.n, &m.k, m.t).to_string()).unwrap();
    let mut n = Nucleo::novo(Ajustes::default());
    let k = Comandos::novo(&mut n, "", true).0;
    let mut c = Cru { n, k, t: m.t + 20 * S, out: vec![], fatos: vec![], fora: vec![] };
    c.n.comecar_em(5_000);
    let r = c.n.herdar(c.t, &Herdada { ativo: Win, papel: Papel::Stop, lado: Lado::Venda, qtd, preco: 166_200.0, disparo: 166_300.0, executada,
                                       medio: if executada > 0 { 166_300.0 } else { 0.0 }, dono: Some(Dono::Manual) });
    estado::retomar(&mut c.n, &mut c.k, &gravado, c.t, la, &mut c.out, &mut c.fatos);
    c.preco(166_400.0);
    (c, r)
}
fn stops(c: &Cru) -> usize {
    c.out.iter().filter(|x| matches!(x, Comando::Stop { .. })).count()
}

#[test]
fn o_stop_de_antes_que_ninguem_confirmou_nao_ganha_um_par() {
    let (mut c, r) = com_o_stop_de_antes(1, 0, um_comprado());
    c.ev(1_100, Evento::Tempo);
    assert!(stops(&c) == 0 && c.out.contains(&Comando::Cancelar { r }), "insiste no cancelamento, e nao poe outro: {:?}", c.out);
    c.ordem(10, r, 0, 0.0, EstadoOrdem::Cancelada);
    assert_eq!((stops(&c), c.n.mesas[0].posicao), (1, 1), "ele acabou: agora sim");
}

#[test]
fn o_stop_de_antes_que_executa_conta_como_o_stop() {
    let (mut c, r) = com_o_stop_de_antes(1, 0, um_comprado());
    c.ordem(500, r, 1, 166_290.0, EstadoOrdem::Executada);
    c.ev(100, Evento::Tempo);
    assert!(c.n.mesas[0].livre() && stops(&c) == 0 && c.mercado().is_empty(), "nenhuma ordem a mais");
    // ele ja' tinha executado 1 de 3 com o motor fora: so' os 2 que faltam mexem na conta
    let la = [NaCorretora { posicao: 2, medio: 166_500.0, compras: (3, 166_500.0), vendas: (1, 166_300.0) }, Default::default(), Default::default()];
    let (mut c, r) = com_o_stop_de_antes(3, 1, la);
    assert_eq!(c.n.mesas[0].posicao, 2);
    c.ordem(500, r, 3, 166_300.0, EstadoOrdem::Executada);
    assert!(c.n.mesas[0].livre() && c.mercado().is_empty());
}

#[test]
fn o_stop_de_antes_que_executa_antes_de_a_posicao_aparecer_fecha_essa_posicao() {
    let (mut c, r) = com_o_stop_de_antes(1, 0, Default::default());
    assert_eq!(c.n.mesas[0].posicao, 0);
    c.ordem(500, r, 1, 166_300.0, EstadoOrdem::Executada);
    c.ev(100, Evento::Tempo);
    assert!(c.n.mesas[0].livre() && c.mercado().is_empty(), "nao e' uma venda nova, para o motor recomprar");
    assert!((c.n.mesas[0].realizado + 40.0).abs() < 1e-9, "{}", c.n.mesas[0].realizado);
    // executou so' uma parte: o que sobra segue com a protecao que tinha
    let (mut c, r) = com_o_stop_de_antes(3, 0, Default::default());
    c.ordem(500, r, 1, 166_300.0, EstadoOrdem::Cancelada);
    assert_eq!((c.n.mesas[0].posicao, stops(&c)), (2, 1));
    assert!(c.mercado().is_empty());
    // e a limite de aumento, que tambem ficou viva, soma na que havia
    let (mut c, _) = com_o_stop_de_antes(1, 0, Default::default());
    c.ev(100, Evento::Fora(Win, Lado::Compra, 1, 166_400.0));
    assert_eq!((c.n.mesas[0].posicao, c.n.mesas[0].dono), (2, Some(Dono::Manual)));
}

#[test]
fn fechar_com_o_stop_de_antes_calado_espera_3_s_e_vai() {
    let (mut c, _) = com_o_stop_de_antes(1, 0, um_comprado());
    c.cmd(r#"{"acao": "fechar"}"#);
    c.ev(2_900, Evento::Tempo);
    assert!(c.mercado().is_empty());
    c.ev(200, Evento::Tempo);
    assert_eq!(c.mercado().len(), 1);
}

/// O motor caiu com uma compra a limite do operador na bolsa; na subida o cancelamento dela ainda nao se confirmou.
fn com_a_limite_de_antes() -> (Cru, Ref) {
    let mut c = Cru { n: Nucleo::novo(Ajustes::default()), k: Comandos::novo(&mut Nucleo::novo(Ajustes::default()), "", true).0, t: as_(10, 0),
                      out: vec![], fatos: vec![], fora: vec![] };
    let r = c.n.herdar(c.t, &Herdada { ativo: Win, papel: Papel::Entrada, lado: Lado::Compra, qtd: 1, preco: 166_400.0, disparo: 0.0, executada: 0,
                                       medio: 0.0, dono: Some(Dono::Manual) });
    estado::retomar(&mut c.n, &mut c.k, &J::Nulo, c.t, Default::default(), &mut c.out, &mut c.fatos);
    c.preco(166_450.0);
    (c, r)
}

#[test]
fn a_limite_de_antes_que_ninguem_confirmou_segue_com_o_cancelamento_pedido() {
    let (mut c, r) = com_a_limite_de_antes();
    let pedidos = |c: &Cru| c.out.iter().filter(|x| **x == Comando::Cancelar { r }).count();
    assert_eq!(pedidos(&c), 0, "a subida ja' pediu: nao repete na hora");
    c.ev(1_100, Evento::Tempo);
    assert_eq!(pedidos(&c), 1, "sem resposta, insiste: {:?}", c.out);
    c.ordem(10, r, 0, 0.0, EstadoOrdem::Cancelada);
    c.ev(5_000, Evento::Tempo);
    assert_eq!((pedidos(&c), c.n.mesas[0].livre()), (1, true), "ela acabou: para de pedir");
}

#[test]
fn a_limite_do_operador_de_antes_que_executa_e_dele() {
    let (mut c, r) = com_a_limite_de_antes();
    c.ordem(500, r, 1, 166_400.0, EstadoOrdem::Executada);
    c.ev(100, Evento::Tempo);
    assert_eq!((c.n.mesas[0].posicao, c.n.mesas[0].dono), (1, Some(Dono::Manual)));
    assert!(c.mercado().is_empty());
}
