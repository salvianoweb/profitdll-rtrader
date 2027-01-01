//! O pregao gravado, tocado no motor como se fosse ao vivo. O nucleo nao sabe que e' uma fita.

use crate::registro::{de_qual, Foto};
use crate::ajustes::Ajustes;
use crate::corretora::{Corretora, Jeito};
use crate::mesa::{Fato, Ns, Papel};
use crate::nucleo::Nucleo;
use crate::relogio::dia_de;
use crate::sinais::{Preparo, Resumo};
use crate::tipos::*;
use std::io::{self, Read};
use std::time::Instant;

const MS: Ns = 1_000_000;
const TAM: usize = 40;

pub struct Fita {
    pub preparo: Preparo,
    /// (ativo, negocio, quando chegou aqui em ns)
    pub negocios: Vec<(Ativo, Negocio, Ns)>,
}

pub fn ler(caminho: &std::path::Path) -> io::Result<Fita> {
    let mut b = Vec::new();
    std::fs::File::open(caminho)?.read_to_end(&mut b)?;
    let ruim = || io::Error::new(io::ErrorKind::InvalidData, "nao e' uma fita do RTrader");
    if b.len() < 28 || &b[..8] != b"RTFITA01" {
        return Err(ruim());
    }
    let f64_em = |i: usize| f64::from_le_bytes(b[i..i + 8].try_into().unwrap());
    let i64_em = |i: usize| i64::from_le_bytes(b[i..i + 8].try_into().unwrap());
    let i32_em = |i: usize| i32::from_le_bytes(b[i..i + 4].try_into().unwrap());
    let n = i32_em(16) as usize;
    let corpo = 28 + 8 * n;
    if b.len() < corpo || (b.len() - corpo) % TAM != 0 || i64_em(corpo - 8) as usize * TAM != b.len() - corpo {
        return Err(ruim());
    }
    let fechamentos = (0..n).map(|k| f64_em(20 + 8 * k)).collect();
    let negocios = (corpo..b.len())
        .step_by(TAM)
        .map(|i| {
            let x = Negocio { ms: i64_em(i), preco: f64_em(i + 8), qtd: i32_em(i + 24) as i64, comprador: i32_em(i + 28),
                              vendedor: i32_em(i + 32), tipo: b[i + 36] as i32 };
            (Ativo::TODOS[b[i + 37].min(2) as usize], x, i64_em(i + 16))
        })
        .collect();
    Ok(Fita { preparo: Preparo { u: f64_em(8), fechamentos, ..Default::default() }, negocios })
}

/// Uma operacao inteira, da entrada ao fechamento.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Operacao {
    pub dono: &'static str,
    pub lado: i64,
    pub entrada_ms: Ms,
    pub entrada: f64,
    pub dobra: Option<(Ms, f64)>,
    pub saida_ms: Ms,
    pub saida: f64,
    /// sem as taxas
    pub reais: f64,
    pub motivo: String,
}

pub struct Resultado {
    pub operacoes: Vec<Operacao>,
    pub fatos: Vec<(Ns, Fato, Foto)>,
    pub negocios: usize,
    pub resumo: Option<Resumo>,
    /// ns por negocio, na media e nos piores
    pub media: f64,
    pub p999: u64,
    pub pior: u64,
}

/// Toca o dia, com todos os sinais ou um `so`. O relogio do motor e' a hora da bolsa.
pub fn tocar(f: &Fita, aj: Ajustes, jeito: Jeito, medir: bool, so: Option<Dono>) -> Resultado {
    let mut m = Nucleo::novo(aj);
    if let Some(d) = so {
        m.ligado = Dono::TODOS.map(|x| x == d);
    }
    if let Some((_, n, _)) = f.negocios.iter().find(|x| x.0 == Ativo::Win) {
        m.preparar(dia_de(n.ms), f.preparo.clone());
    }
    let mut c = Corretora::nova(jeito, 1);
    let (mut out, mut fatos, mut todos) = (Vec::with_capacity(16), Vec::with_capacity(16), Vec::new());
    let mut ops: Vec<Operacao> = Vec::new();
    let mut tempos = Vec::with_capacity(if medir { f.negocios.len() } else { 0 });
    let mut agora = i64::MIN / 2;
    let comeco = Instant::now();
    for (a, n, _) in &f.negocios {
        agora = agora.max(n.ms * MS);
        let t = medir.then(Instant::now);
        m.evento(agora, &Evento::Negocio(*a, *n), &mut out, &mut fatos);
        if let Some(t) = t {
            tempos.push(t.elapsed().as_nanos() as u32);
        }
        if out.is_empty() && fatos.is_empty() && c.parada() && c.vivas(*a) == 0 {
            c.negocio(agora, *a, n.preco);
            continue;
        }
        loop {
            todos.extend(fatos.iter().map(|x| (agora, x.clone(), Foto::de(&m, de_qual(x)))));
            colher(&mut fatos, n.ms, &mut ops);
            let entradas: Vec<Ref> = m.do_sinal.drain(..).filter(|x| x.papel == Papel::Entrada).map(|x| x.r).collect();
            c.receber(agora, &out, |r| entradas.contains(&r));
            out.clear();
            c.negocio(agora, *a, n.preco);
            match c.aviso(agora) {
                Some((_, ev)) => m.evento(agora, &ev, &mut out, &mut fatos),
                None if m.urgente() && out.is_empty() && fatos.is_empty() => {
                    m.evento(agora, &Evento::Tempo, &mut out, &mut fatos);
                    if out.is_empty() && fatos.is_empty() {
                        break;
                    }
                }
                None => break,
            }
        }
    }
    let total = comeco.elapsed().as_nanos() as f64;
    tempos.sort_unstable();
    let q = |p: f64| tempos.get(((tempos.len() as f64 * p) as usize).min(tempos.len().saturating_sub(1))).map_or(0, |x| *x as u64);
    Resultado { operacoes: ops, fatos: todos, negocios: f.negocios.len(), resumo: m.resumo(), media: total / f.negocios.len().max(1) as f64,
                p999: q(0.999), pior: q(1.0) }
}

fn colher(fatos: &mut Vec<Fato>, ms: Ms, ops: &mut Vec<Operacao>) {
    for f in fatos.drain(..) {
        match f {
            Fato::Executou { papel: Papel::Entrada, lado, preco, .. } => {
                ops.push(Operacao { lado: lado.sinal(), entrada_ms: ms, entrada: preco, ..Default::default() });
            }
            Fato::Executou { papel: Papel::Dobra, preco, .. } => {
                if let Some(o) = ops.last_mut() {
                    o.dobra = Some((ms, preco));
                }
            }
            Fato::Executou { preco, .. } => {
                if let Some(o) = ops.last_mut() {
                    (o.saida_ms, o.saida) = (ms, preco);
                }
            }
            Fato::Fechou { dono, reais, contratos, motivo, .. } => {
                if let Some(o) = ops.last_mut() {
                    o.dono = dono.map_or("", Dono::nome);
                    o.reais = reais - 0.25 * contratos as f64;
                    o.motivo = motivo.map_or(String::new(), |m| format!("{m:?}").to_lowercase());
                }
            }
            _ => {}
        }
    }
}
