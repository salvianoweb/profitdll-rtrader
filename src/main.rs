//! O programa:
//!   `rtrader motor --conta real|simulador|swing [--anterior AAAAMMDD] [--so-olhar] [--minutos N] [--pasta P] [--dados D]`
//!        o motor ao vivo; sai com 0 (fim), 75 (subir de novo), 77 (o mesmo, sem que nada tenha caido), 76 (outra conta) ou 1 (nao pode subir);
//!   `rtrader fita [--estudo] [--medir] [--so <sinal>]... [--historia <arquivo>] <arquivos>`
//!        toca pregoes gravados e mostra cada operacao; com a historia, o preparo sai dela e o pregao entra nela; com
//!        `--registro <arquivo>`, escreve tambem o registro como o motor ao vivo o escreve;
//!   `rtrader velocidade <arquivo> HH:MM:SS [s]`     mede, em tempo real, do aviso da DLL ate' a ordem.

use rtrader::ajustes::Ajustes;
use rtrader::conta::Modalidade;
use rtrader::corretora::Jeito;
use rtrader::fita;
use rtrader::historia::{dia_de_troca, Historia};
use rtrader::relogio::{aaaammdd, dia_de, hms};
use rtrader::tipos::Dono;
use rtrader::vivo::Opcoes;
use rtrader::mapa::Mapa;
use rtrader::mesa::Fato;
use rtrader::ponte::trancar;
use rtrader::registro::{Enviada, Foto, Nota, Registro};
use std::io::Write;
use std::path::Path;
use std::sync::{Arc, Mutex};

fn velocidade(args: &[String]) -> Option<()> {
    let f = fita::ler(Path::new(args.first()?)).ok()?;
    let hora: Vec<i64> = args.get(1)?.split(':').map(|x| x.parse().ok()).collect::<Option<_>>()?;
    let &[h, m, seg] = hora.as_slice() else { return None };
    let dia = rtrader::relogio::inicio_do_dia(f.negocios.first()?.1.ms);
    let de = dia + ((h * 60 + m) * 60 + seg) * 1000;
    let s = args.get(2).map_or(Some(10), |x| x.parse().ok())?;
    println!("tamanhos: negocio {} bytes, aviso na fila {} bytes", std::mem::size_of::<rtrader::tipos::Negocio>(),
             std::mem::size_of::<rtrader::motor::Entrada>());
    use rtrader::{motor::ACORDADA, velocidade::ENVIO_EXPERIMENTAL};
    let perfis = [(0, 0, false), (0, 0, true), (50, 50, true), (200, 200, true),
                  (ACORDADA.as_micros() as u64, ENVIO_EXPERIMENTAL.as_micros() as u64, true)];
    for (us, envio, na_frente) in perfis {
        let r = rtrader::velocidade::medir_com_esperas(&f, de, s, 900, std::time::Duration::from_micros(us),
                                                      std::time::Duration::from_micros(envio), na_frente);
        let k = |x: i64| x as f64 / 1000.0;
        let perfil = if us == envio { format!("acordada {us:>3} us") } else { format!("decisao {us} us, envio {envio} us") };
        println!("{perfil}, na frente {na_frente:5} | {} negocios: espera na fila 50% ate {:.1} us, 99% ate {:.1} us, pior {:.0} us | {} ordens: \
                  do aviso ao envio 50% ate {:.1} us, 99% ate {:.1} us, pior {:.0} us", r.negocios, k(r.espera.ate(0.5)),
                 k(r.espera.ate(0.99)), k(r.espera.pior), r.reacao.n, k(r.reacao.ate(0.5)), k(r.reacao.ate(0.99)), k(r.reacao.pior));
    }
    Some(())
}

fn opcoes(args: &[String]) -> Option<Opcoes> {
    let mut conta = None;
    let mut o = Opcoes { modalidade: Modalidade::Simulador, so_olhar: false, minutos: None, anterior: None, pasta: r"C:\rtrader\pasta".into(),
                         dados: r"C:\rtrader\dados".into(), ate: 20 * 3600 };
    let mut i = args.iter();
    while let Some(a) = i.next() {
        match a.as_str() {
            "--so-olhar" => o.so_olhar = true,
            "--conta" => conta = Some(Modalidade::de(i.next()?)?),
            "--anterior" => o.anterior = Some(i.next()?.parse().ok()?),
            "--minutos" => o.minutos = Some(i.next()?.parse().ok()?),
            "--pasta" => o.pasta = i.next()?.into(),
            "--dados" => o.dados = i.next()?.into(),
            _ => return None,
        }
    }
    o.modalidade = conta?; // a conta nunca e' suposta
    Some(o)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("velocidade") {
        if velocidade(&args[1..]).is_none() {
            eprintln!("uso: rtrader velocidade <arquivo.fita> HH:MM:SS [segundos]");
            std::process::exit(2);
        }
        return;
    }
    if args.first().map(String::as_str) == Some("slots") {
        print!("{}", rtrader::slots::lista());
        return;
    }
    if args.first().map(String::as_str) == Some("motor") {
        if rtrader::slots::ENSAIO {
            eprintln!("este programa e' o de ensaio (com os sinais de prova): ele nao sobe o motor. Compile sem `--features ensaio`");
            std::process::exit(2);
        }
        match opcoes(&args[1..]) {
            Some(o) => rtrader::vivo::motor(o),
            None => {
                eprintln!("uso: rtrader motor --conta real|simulador|swing [--anterior AAAAMMDD] [--so-olhar] [--minutos N] [--pasta P] [--dados D]");
                std::process::exit(2);
            }
        }
    }
    if args.first().map(String::as_str) != Some("fita") || !tocar_fitas(&args[1..]) {
        eprintln!("uso: rtrader fita [--estudo] [--medir] [--so <sinal>]... [--historia <arquivo>] <arquivo.fita> ...");
        std::process::exit(2);
    }
}

/// As linhas que o motor ao vivo escreveria com estes fatos (o envio leva 2 ms, a identidade e' inventada).
fn registrar(arq: &Path, fatos: &[(i64, Fato, Foto)]) -> std::io::Result<()> {
    let mapa = Arc::new(Mutex::new(Mapa::default()));
    let mut r = Registro::novo(mapa.clone());
    let mut texto = String::new();
    for (t, f, foto) in fatos {
        let mut notas = vec![Nota::Fato(*t, f.clone(), *foto)];
        if let Fato::Enviou { r, .. } = f {
            let id = 900_000_000_000 + *r as i64;
            trancar(&mapa).por(*r, id);
            notas.push(Nota::Enviada(Enviada { t: t + 2_000_000, r: *r, volta: Ok(id), nasceu: *t, antes: t + 10_000 }));
        }
        for n in notas {
            texto.extend(r.linhas(n).into_iter().map(|l| l + "\r\n"));
        }
    }
    std::fs::OpenOptions::new().create(true).append(true).open(arq)?.write_all(texto.as_bytes())
}

fn tocar_fitas(args: &[String]) -> bool {
    let (mut estudo, mut medir, mut so, mut historia, mut registro, mut arquivos) = (false, false, vec![], None, None, vec![]);
    let mut i = args.iter();
    while let Some(a) = i.next() {
        match a.as_str() {
            "--estudo" => estudo = true,
            "--medir" => medir = true,
            "--so" => match i.next().and_then(|n| Dono::TODOS.into_iter().find(|d| d.nome() == n)) {
                Some(d) => so.push(Some(d)),
                None => return false,
            },
            "--historia" => match i.next() {
                Some(h) => historia = Some(Path::new(h)),
                None => return false,
            },
            "--registro" => match i.next() {
                Some(r) => registro = Some(Path::new(r)),
                None => return false,
            },
            _ => arquivos.push(a),
        }
    }
    if so.is_empty() {
        so.push(None);
    }
    for a in &arquivos {
        let mut f = match fita::ler(Path::new(a)) {
            Ok(f) => f,
            Err(e) => {
                eprintln!("{a}: {e}");
                return false;
            }
        };
        let Some(dia) = f.negocios.first().map(|x| dia_de(x.1.ms)) else { continue };
        let mut h = historia.map(Historia::ler);
        if let Some(h) = &h {
            match h.preparo(dia, dia_de_troca(dia)) {
                Ok(p) => f.preparo = p,
                Err(e) => println!("{}: {e}", aaaammdd(dia)),
            }
        }
        let mut resumo = None;
        for &so in &so {
            let mut aj = Ajustes::default();
            let jeito = if estudo {
                aj.oco_ligado = false; // o estudo sai pelo negocio, sem perna na corretora
                Jeito::ESTUDO
            } else {
                Jeito::REAL
            };
            let r = fita::tocar(&f, aj, jeito, medir, so);
            let q = so.map_or("todos", Dono::nome);
            println!("{} {q}: {} negocios, u {}, {:.0} ns por negocio{}", aaaammdd(dia), r.negocios, f.preparo.u,
                     r.media,
                     if medir { format!(" (99,9%: {} ns; pior: {} us)", r.p999, r.pior / 1000) } else { String::new() });
            for o in &r.operacoes {
                println!("  {} {q} {} {} {} {} -> {} {} {} dobra {:?} R$ {:.2} | {} {}", aaaammdd(dia), o.dono,
                         if o.lado > 0 { "compra" } else { "venda" }, hms(o.entrada_ms), o.entrada, hms(o.saida_ms), o.saida,
                         o.motivo, o.dobra.map(|d| d.1), o.reais, o.entrada_ms, o.saida_ms);
            }
            if let Some(arq) = registro {
                if let Err(e) = registrar(arq, &r.fatos) {
                    eprintln!("{}: {e}", arq.display());
                }
            }
            resumo = r.resumo;
        }
        if let (Some(h), Some(r), Some(arq)) = (&mut h, resumo, historia) {
            if !h.refazer(dia, r) {
                println!("{}: a base esta' cortada (faltam nela minutos que o motor viu): fica o pregao do motor", aaaammdd(dia));
            }
            if let Err(e) = h.gravar(arq) {
                eprintln!("{}: {e}", arq.display());
                return false;
            }
        }
    }
    !arquivos.is_empty()
}
