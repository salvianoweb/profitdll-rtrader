//! A mesa contra uma corretora ruim: atrasos, recusas, parciais, avisos perdidos, o operador fechando por fora. O que tem de
//! valer sempre: no fim nada aberto nem ordem viva, a conta do motor igual a' da corretora, e a posicao nunca maior do que
//! o que se pediu.

use rtrader::ajustes::Ajustes;
use rtrader::corretora::{Corretora, Jeito, Sorte};
use rtrader::gestao::{Plano, Protecoes};
use rtrader::mesa::{Cx, Fato, Mesa, Papel};
use rtrader::tipos::*;

const MS: i64 = 1_000_000;
const S: i64 = 1000 * MS;
const INICIO: i64 = 1_797_253_200_000 * MS; // 14/12/2026 10:00

#[derive(Default, Debug)]
struct Placar {
    dias: u32,
    entrou: u32,
    dobrou: u32,
    residuo: u32,
    maior: i64,
    duas_pernas: u32,
    reduziu: u32,
    fora: u32,
    quedas: u32,
    /// dias em que o operador pelo celular, o ganho e o stop executaram os tres
    os_tres: u32,
}

struct Dia {
    m: Mesa,
    aj: Ajustes,
    c: Corretora,
    prox: Ref,
    t: i64,
    fatos: Vec<Fato>,
    quando: Vec<i64>,
    /// a 1a vez em que as reducoes a caminho passaram da posicao
    passou: Option<String>,
    /// o servidor de ordens esta' fora para o motor; ate' quando esta' de verdade; e os avisos que ainda nao chegaram ao motor
    fora: bool,
    fora_ate: i64,
    chegam: Vec<(i64, Evento)>,
}

impl Dia {
    fn com<R>(&mut self, f: impl FnOnce(&mut Mesa, &mut Cx) -> R) -> R {
        let mut out = Vec::new();
        let r = {
            let mut cx = Cx { agora: self.t, prox: &mut self.prox, aj: &self.aj, out: &mut out, fatos: &mut self.fatos };
            f(&mut self.m, &mut cx)
        };
        let novas = self.quando.len();
        self.quando.resize(self.fatos.len(), self.t);
        if self.fatos[novas..].iter().any(|f| matches!(f, Fato::Enviou { papel: Papel::Reducao, .. })) {
            let vai: i64 = self.m.vivas().filter(|o| o.papel == Papel::Reducao).map(|o| o.resta()).sum();
            if vai > self.m.posicao.abs() && self.passou.is_none() {
                self.passou = Some(format!("{vai} a reduzir com a posicao em {}", self.m.posicao));
            }
        }
        if self.fora {
            self.recusar(out);
        } else {
            self.c.receber(self.t, &out, |_| false);
        }
        self.c.chegar(self.t);
        self.avisos();
        r
    }
    /// Com o servidor de ordens fora nada sai: a DLL recusa na hora, e a consulta nao traz nada.
    fn recusar(&mut self, out: Vec<Comando>) {
        for c in out {
            let ev = match c {
                Comando::Cancelar { r } => Evento::Cancelamento(r, false),
                Comando::Alterar { r, .. } => Evento::Alteracao(r, false),
                Comando::Consultar { .. } => continue,
                Comando::Mercado { r, .. } | Comando::Limite { r, .. } | Comando::Stop { r, .. } =>
                    Evento::Ordem(r, Situacao { executada: 0, medio: 0.0, estado: EstadoOrdem::Recusada }),
            };
            self.chegam.push((self.t, ev));
        }
    }
    fn avisos(&mut self) {
        loop {
            // o que a bolsa fez na queda so' se sabe na volta, em ate' 1,5 s
            while let Some((_, ev)) = self.c.aviso(self.t) {
                let quando = if self.t < self.fora_ate { self.fora_ate + self.c.sorte.entre(0, 1_500) * MS } else { self.t };
                self.chegam.push((quando, ev));
            }
            let Some(k) = self.chegam.iter().position(|x| x.0 <= self.t) else { return };
            let ev = self.chegam.remove(k).1;
            self.com(|m, cx| match ev {
                Evento::Ordem(r, s) => m.ordem(cx, r, s),
                Evento::Cancelamento(r, ok) => m.cancelamento(cx, r, ok),
                Evento::Alteracao(r, ok) => m.alteracao(cx, r, ok),
                Evento::Fora(_, lado, q, p) => {
                    m.fora(cx, lado, q, p);
                    true
                }
                _ => false,
            });
        }
    }
}

/// Uma saida a mercado que abriu posicao: a que ela fechava ja' tinha saido, e o motor nao esperou para saber.
fn a_saida_abriu(d: &Dia) -> Option<String> {
    let mut pos = 0;
    for (t, r, _, lado, q, _) in &d.c.execucoes {
        let antes: i64 = pos;
        pos += lado.sinal() * q;
        let saida = d.fatos.iter().any(|f| matches!(f, Fato::Enviou { r: x, papel: Papel::Saida, .. } if x == r));
        if saida && pos != 0 && antes.signum() != pos.signum() {
            return Some(format!("aos {} ms a saida #{r} levou a posicao de {antes} a {pos}", (t - INICIO) / MS));
        }
    }
    None
}

fn um_dia(semente: u64, jeito: Jeito, por_fora: bool, quedas: bool, p: &mut Placar) -> Result<(), String> {
    let mut x = Sorte(semente ^ 0xabcdef);
    let mut d = Dia { m: Mesa::nova(Ativo::Win), aj: Ajustes::default(), c: Corretora::nova(jeito, semente), prox: 1, t: INICIO,
                      fatos: Vec::new(), quando: Vec::new(), passou: None, fora: false, fora_ate: 0, chegam: Vec::new() };
    // com o servidor de ordens fora, a posicao que a DLL mostra e' a de antes, ou nenhuma; ela acerta em ate' 1,5 s depois da volta
    let (mut velha, mut sabe) = ((0, 0.0), 0);
    d.aj.oco_alterar_min_s = [0.0, 0.1, 1.0][x.entre(0, 2) as usize];
    d.m.plano = Plano { u: 2960.0, prazo: x.entre(0, 1) * 20_000, antes: x.entre(-30, 30) as f64 };
    let mut preco = 166_500.0;
    let (passos, anda) = (2_500, x.entre(1, 12));
    let mut leitura = d.t;
    // o respiro do sinal (2 s no motor) e' maior que o intervalo da leitura da posicao (0,7 s): sem ele, uma entrada
    // poderia sair antes de a corretora desmentir a conta, ou de chegar o aviso da ordem de fora (0,3 s)
    let respiro = if por_fora { S } else { 0 };
    let mut ultima = 0;
    for k in 0..passos {
        let acabou = k > passos * 3 / 4;
        d.t += x.entre(1, 40) * MS;
        preco += 5.0 * x.entre(-anda, anda) as f64;
        d.c.negocio(d.t, Ativo::Win, preco);
        d.avisos();
        // a ronda so' conta que ele voltou no olhar seguinte, e os avisos podem chegar antes
        if d.fora && d.t >= d.fora_ate + 20 * MS {
            (d.fora, sabe) = (false, d.fora_ate + x.entre(0, 1_500) * MS);
            d.com(|m, cx| m.servidor_voltou(cx));
        } else if quedas && !d.fora && !acabou && x.vez(0.002) {
            d.fora = true;
            velha = if x.vez(0.5) { (0, 0.0) } else { (d.c.posicao[0], d.c.medio[0]) };
            d.fora_ate = d.t + x.entre(200, 12_000) * MS;
            d.m.servidor_caiu();
            p.quedas += 1;
        }
        let n = Negocio { ms: d.t / MS, preco, qtd: 1, tipo: 2, ..Default::default() };
        if d.com(|m, cx| m.negocio(cx, &n, n.ms)) {
            d.com(|m, cx| m.dobrar(cx));
            p.dobrou += 1;
        }
        if d.t - leitura > 700 * MS {
            leitura = d.t;
            let (q, medio) = if d.fora || d.t < sabe { velha } else { (d.c.posicao[0], d.c.medio[0]) };
            d.com(|m, cx| m.corretora(cx, q, medio, false));
        }
        if !acabou && d.m.livre() && !d.m.em_duvida() && d.t - ultima >= respiro && x.vez(0.02) {
            let lado = if x.vez(0.5) { Lado::Compra } else { Lado::Venda };
            let (dono, q) = if x.vez(0.5) && N_SINAIS > 0 { (Dono::SINAIS[x.entre(0, N_SINAIS as i64 - 1) as usize], 1) } else { (Dono::Manual, x.entre(1, 3)) };
            d.com(|m, cx| m.entrar(cx, dono, lado, q, 0.0));
            p.entrou += 1;
        } else if d.m.posicao != 0 && x.vez(0.004) {
            match x.entre(0, 3) {
                0 => d.com(|m, cx| m.sair(cx, Motivo::Operador)),
                1 if d.m.posicao.abs() > 1 => {
                    // o operador repete o pedido antes de o 1o executar, as vezes
                    let q = x.entre(1, d.m.posicao.abs() - 1);
                    for _ in 0..x.entre(1, 2) {
                        d.com(|m, cx| m.reduzir(cx, q));
                    }
                    p.reduziu += 1;
                }
                2 => {
                    let alvo = x.entre(5, 60) as f64;
                    let pr = Protecoes { stop_pts: Some(5.0 * alvo), gain_pts: Some(4.0 * alvo), trail_gatilho_pts: Some(alvo),
                                         trail_dist_pts: Some(alvo), ..Default::default() };
                    d.com(|m, cx| m.proteger(cx, pr, cx.agora / MS));
                }
                // com o servidor fora o motor nao sabe dele; so' nao cruza com uma ordem que ja' estava a caminho
                _ if por_fora && (!quedas || d.fora && d.c.parada()) => {
                    // o operador zera pelo celular: a corretora fecha e o motor nao fica sabendo pela ordem
                    d.c.zerar_por_fora(d.t, Ativo::Win);
                    p.fora += 1;
                }
                _ => {}
            }
        }
        if !d.m.livre() {
            ultima = d.t;
        }
        let vivas: Vec<_> = d.m.ordens().iter().filter(|o| o.viva()).collect();
        assert!(d.m.vivas().map(|o| o.r).eq(vivas.iter().map(|o| o.r)), "semente {semente} passo {k}");
        let papel = |q: Papel| vivas.iter().filter(|o| o.papel == q).count();
        if papel(Papel::Stop) > 1 || papel(Papel::Alvo) > 1 || papel(Papel::Saida) > 1 {
            p.duas_pernas += 1;
            return Err(format!("semente {semente} passo {k}: ordem repetida {vivas:?}"));
        }
    }
    if quedas {
        (d.fora, d.fora_ate) = (false, d.fora_ate.min(d.t));
        d.com(|m, cx| m.servidor_voltou(cx));
    }
    // o fim do dia: fecha e deixa o relogio andar
    d.com(|m, cx| m.sair(cx, Motivo::Zeragem));
    for _ in 0..40_000 {
        d.t += 5 * MS;
        if d.t % (700 * MS) < 5 * MS {
            let (q, medio) = (d.c.posicao[0], d.c.medio[0]);
            d.com(|m, cx| m.corretora(cx, q, medio, false));
        }
        d.c.chegar(d.t);
        d.avisos();
        d.com(|m, cx| m.reconciliar(cx));
        // sem o aviso, a sobra vira do operador (com alerta) e e' ele quem fecha; com o aviso, o motor fecha sozinho
        if jeito.some > 0.0 && d.m.dono == Some(Dono::Manual) && !d.m.saindo() {
            d.com(|m, cx| m.sair(cx, Motivo::Operador));
        }
        if d.t % S < 5 * MS && d.m.livre() && d.c.posicao[0] == 0 && d.c.vivas(Ativo::Win) == 0 && d.c.parada() {
            break;
        }
    }
    // na queda ninguem cancela as pernas: o operador pelo celular, o stop e o ganho podem executar os tres. Sem queda, so' se os
    // tres couberem no tempo de um cancelamento chegar: raro, e quem chama confere quanto
    p.os_tres += u32::from(por_fora && !quedas && d.c.maior[0] > 3);
    if d.c.maior[0] > if quedas || por_fora { 6 } else { 3 } {
        let mut h: Vec<_> = d.c.execucoes.iter().map(|e| (e.0, format!("bolsa  #{} {:?} {} a {}", e.1, e.3, e.4, e.5))).collect();
        h.extend(d.fatos.iter().zip(&d.quando).map(|(f, t)| (*t, format!("motor  {f:?}"))));
        h.sort_by_key(|x| x.0);
        let mut pos = 0;
        let mut txt = String::new();
        for (t, l) in &h {
            if let Some(e) = d.c.execucoes.iter().find(|e| e.0 == *t && l.starts_with(&format!("bolsa  #{} ", e.1))) {
                pos += e.3.sinal() * e.4;
            }
            txt += &format!("{:>9} ms  {pos:>3}  {l}\n", (t - INICIO) / MS);
        }
        return Err(format!("semente {semente}: a posicao chegou a {}\n{txt}", d.c.maior[0]));
    }
    if let Some(e) = d.passou.take().or_else(|| a_saida_abriu(&d).filter(|_| quedas)) {
        return Err(format!("semente {semente}: {e}"));
    }
    p.dias += 1;
    p.maior = p.maior.max(d.c.maior[0]);
    p.residuo += d.fatos.iter().filter(|f| matches!(f, Fato::Saindo { motivo: Motivo::Residuo, .. })).count() as u32;
    if d.c.posicao[0] != 0 || d.m.posicao != 0 || d.c.vivas(Ativo::Win) != 0 || !d.m.livre() {
        return Err(format!("semente {semente}: terminou com corretora {} motor {} vivas {} {:?}\n{:#?}", d.c.posicao[0],
                           d.m.posicao, d.c.vivas(Ativo::Win), d.m.ordens(), &d.fatos[d.fatos.len().saturating_sub(12)..]));
    }
    // o dinheiro: o que o motor contou e' o que a corretora executou
    {
        let caixa: f64 = d.c.execucoes.iter().map(|e| -e.3.f() * e.4 as f64 * e.5 * 0.2).sum();
        if (caixa - d.m.realizado).abs() > 0.01 && jeito.some == 0.0 {
            return Err(format!("semente {semente}: corretora R$ {caixa:.2}, motor R$ {:.2}", d.m.realizado));
        }
    }
    Ok(())
}

fn rodar(n: u64, jeito: Jeito, por_fora: bool) -> Placar {
    rodar_com(n, jeito, por_fora, false)
}

fn rodar_com(n: u64, jeito: Jeito, por_fora: bool, quedas: bool) -> Placar {
    let mut p = Placar::default();
    let mut erros = Vec::new();
    for s in 0..n {
        if let Err(e) = um_dia(s, jeito, por_fora, quedas, &mut p) {
            erros.push(e);
        }
    }
    println!("{p:?}, {} erros", erros.len());
    assert!(erros.is_empty(), "{} erros; o 1o: {}", erros.len(), erros[0]);
    p
}

/// quantos dias por cenario; `CAOS=20000` para a rodada longa
fn dias() -> u64 {
    std::env::var("CAOS").ok().and_then(|x| x.parse().ok()).unwrap_or(300)
}
const CALMA: Jeito =
    Jeito { ida_entrada: (3, 15), ida: (3, 15), volta: (2, 20), deslize: 2.5, recusa: 0.0, parcial: 0.0, some: 0.0 };

#[test]
fn corretora_boa() {
    let p = rodar(dias(), CALMA, false);
    assert!(p.entrou > 1000 && (p.dobrou > 20 || N_SINAIS == 0), "{p:?}");
}

#[test]
fn atrasada_com_recusa_e_parcial() {
    let p = rodar(dias(), Jeito { ida: (1, 300), ida_entrada: (1, 300), volta: (1, 400), recusa: 0.1, parcial: 0.5, ..CALMA }, false);
    assert!(p.maior <= 3, "a posicao passou do pedido: {}", p.maior);
}

#[test]
fn aviso_que_some() {
    rodar(dias(), Jeito { ida: (1, 60), volta: (1, 100), some: 0.05, recusa: 0.03, parcial: 0.3, ..CALMA }, false);
}

#[test]
fn o_operador_fecha_por_fora() {
    let p = rodar(dias(), Jeito { ida: (1, 60), volta: (1, 100), ..CALMA }, true);
    assert!(p.fora > 100);
    assert!(u64::from(p.os_tres) * 1000 <= dias(), "a sobra das pernas deixou de ser rara: {p:?}");
}

#[test]
fn o_operador_fecha_por_fora_e_avisos_somem() {
    let p = rodar(dias(), Jeito { ida: (1, 60), volta: (1, 100), some: 0.05, ..CALMA }, true);
    assert!(p.fora > 100);
    assert!(u64::from(p.os_tres) * 1000 <= dias(), "a sobra das pernas deixou de ser rara: {p:?}");
}

#[test]
fn o_servidor_de_ordens_cai_e_volta() {
    for por_fora in [false, true] {
        let p = rodar_com(dias(), Jeito { ida: (1, 60), volta: (1, 100), ..CALMA }, por_fora, true);
        assert!(p.quedas > 100 && (p.fora > 10) == por_fora);
    }
}
