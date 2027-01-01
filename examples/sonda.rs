//! O envio, a alteracao e o cancelamento pela DLL de verdade, com o codigo do motor. So' na conta do SIMULADOR, longe do preco.
//!     sonda <ativo> <disparo> <limite do stop> <limite da compra> <WIN> <WDO> <BIT (os contratos)>

use rtrader::dll::{estado, Dll, Mao, Tipo, CONEXAO};
use rtrader::tipos::*;
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

const SIMULADOR: (&str, i32) = ("100000001", 90001);

fn espera(s: u64, f: impl Fn() -> bool) -> bool {
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(s) {
        if f() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    false
}

fn main() {
    let v: Vec<String> = std::env::args().skip(1).collect();
    let a = Ativo::de(&v[0]).unwrap();
    let n = |k: usize| v[k].parse::<f64>().unwrap();
    let e = |k: &str| std::env::var(k).unwrap();
    let ((x, _x), (y, _y)) = (channel(), channel());
    let dll = Dll::carregar(&e("PROFIT_DLL_PATH"), x, y).unwrap();
    dll.entrar(&e("PROFIT_KEY"), &e("PROFIT_USER"), &e("PROFIT_PASS")).unwrap();
    assert!(espera(60, || CONEXAO.cotacao()), "sem cotacao");
    dll.fixar(&[v[4].clone(), v[5].clone(), v[6].clone()], &[]).unwrap();
    let quem = (SIMULADOR.0.to_string(), SIMULADOR.1);
    assert!(espera(40, || dll.contas().contains(&quem)), "sem a conta do simulador");
    assert!(espera(30, || CONEXAO.roteia()), "sem roteamento");
    let la = Mao::nova(dll, SIMULADOR.0, SIMULADOR.1, &e("PROFIT_SENHA_ROTEAMENTO"));
    let ver = |q: &str, id: i64, ms: u64| {
        let t = Instant::now();
        let mut antes = String::new();
        while t.elapsed() < Duration::from_millis(ms) {
            if let Some(f) = la.ordem(id) {
                let s = format!("{} tipo {} lado {} qtd {} preco {} disparo {} estado {} ({:?}) '{}'", f.ticker, f.tipo, f.lado, f.qtd, f.preco,
                                f.disparo, f.estado, estado(f.estado), f.texto);
                if s != antes {
                    println!("  {q} +{:>4} ms: {s}", t.elapsed().as_millis());
                    antes = s;
                }
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    let tick = a.tick();
    for (nome, lado, tipo, novo) in [
        ("stop", Lado::Venda, Tipo::Stop { disparo: n(1), limite: n(2) }, (n(2) + 2.0 * tick, n(1) + 2.0 * tick)),
        ("limite", Lado::Compra, Tipo::Limite(n(3)), (n(3) + 2.0 * tick, 0.0)),
    ] {
        let r = la.enviar(a, lado, 1, tipo);
        println!("{nome}: enviar -> {r:?}");
        let Ok(id) = r else { continue };
        ver("depois do envio", id, 60);
        println!("{nome}: alterar para {novo:?} -> {:?}", la.alterar(id, 1, novo.0, novo.1));
        ver("depois de alterar", id, 250);
        println!("{nome}: cancelar -> {:?}", la.cancelar(id));
        ver("depois de cancelar", id, 2000);
    }
    // no instante do envio, enquanto a ordem ainda vive: cada resposta diferente, com o estado da ordem
    for (nome, altera) in [("alterar", true), ("cancelar", false)] {
        for (q, lado, tipo, novo) in [("stop", Lado::Venda, Tipo::Stop { disparo: n(1), limite: n(2) }, (n(2) + 2.0 * tick, n(1) + 2.0 * tick)),
                                      ("limite", Lado::Compra, Tipo::Limite(n(3)), (n(3) + 2.0 * tick, 0.0))] {
            let Ok(id) = la.enviar(a, lado, 1, tipo) else { continue };
            let t = Instant::now();
            let mut antes = String::new();
            while t.elapsed() < Duration::from_millis(1500) {
                let r = if altera { la.alterar(id, 1, novo.0, novo.1) } else { la.cancelar(id) };
                let f = la.ordem(id).unwrap();
                let s = format!("{r:?}; estado {} preco {} disparo {} '{}'", f.estado, f.preco, f.disparo, f.texto);
                if s != antes {
                    println!("{nome} {q} +{:>7} us: {s}", t.elapsed().as_micros());
                    antes = s;
                }
            }
        }
    }
    let vivas: Vec<_> = la.ordens().into_iter().filter(|f| estado(f.estado) == Some(EstadoOrdem::Viva)).map(|f| f.local).collect();
    println!("vivas no fim: {vivas:?}; posicao: {:?}", Ativo::TODOS.map(|x| la.posicao(x).map(|p| p.posicao)));
    dll.sair();
}
