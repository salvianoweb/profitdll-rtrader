//! As threads de verdade: o pedido do operador, o aviso da corretora e a parada, em tempo real.

use rtrader::ajustes::Ajustes;
use rtrader::atraso::Atraso;
use rtrader::comandos::Comandos;
use rtrader::json::J;
use rtrader::motor::{decidir, enviar, relogio_fino, Entrada, Ordem, Saida, ACORDADA};
use rtrader::velocidade::ENVIO_EXPERIMENTAL;
use rtrader::nucleo::Nucleo;
use rtrader::tipos::*;
use std::sync::mpsc::channel;
use std::thread;
use std::time::{Duration, Instant};

#[test]
fn do_pedido_do_operador_ate_a_corretora_e_de_volta() {
    relogio_fino();
    let (entra, rx) = channel();
    let (sai, tx) = channel();
    let volta = entra.clone();
    let (visto, ver) = channel();
    let comeco = Instant::now();
    // 14/12/2026 10:00 mais o tempo de verdade
    let agora = move || (1_797_253_200_000 * 1_000_000) + comeco.elapsed().as_nanos() as i64;
    let decide = thread::spawn(move || {
        let mut n = Nucleo::novo(Ajustes::default());
        let mut c = Comandos::novo(&mut n, "", false).0;
        decidir(&mut n, &mut c, &mut Atraso::novo(120), rx, sai, ACORDADA, agora, |_, _, _| {});
        (n.mesas[0].posicao, n.mesas[0].livre())
    });
    let envia = thread::spawn(move || {
        enviar(tx, ACORDADA, move |Ordem { nasceu, o }| {
            let _ = visto.send(Instant::now());
            match o {
                Saida::Comando(Comando::Mercado { r, qtd, .. }) => {
                    let s = Situacao { executada: qtd, medio: 166_500.0, estado: EstadoOrdem::Executada };
                    let _ = volta.send(Entrada::Evento(nasceu, Evento::Ordem(r, s)));
                }
                Saida::Comando(Comando::Cancelar { r }) => {
                    let s = Situacao { executada: 0, medio: 0.0, estado: EstadoOrdem::Cancelada };
                    let _ = volta.send(Entrada::Evento(nasceu, Evento::Ordem(r, s)));
                }
                _ => {}
            }
        })
    });
    let pede = |s: &str| {
        let (a, b) = channel();
        let t = Instant::now();
        entra.send(Entrada::Pedido(J::ler(&format!(r#"{{"id": "1", "comandos": [{s}]}}"#)).unwrap(), a)).unwrap();
        let r = b.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(r.get("resultados").lista()[0].get("ok").sim(), "{r}");
        t
    };
    let t = pede(r#"{"acao": "ordem_manual", "lado": 1, "qtd": 1, "stop_pts": 200, "gain_pts": 200}"#);
    let foi = ver.recv_timeout(Duration::from_secs(2)).unwrap() - t;
    println!("do pedido ao envio: {foi:?}");
    assert!(foi < Duration::from_millis(100));
    thread::sleep(Duration::from_millis(100));
    pede(r#"{"acao": "fechar"}"#);
    thread::sleep(Duration::from_millis(200));
    entra.send(Entrada::Parar).unwrap();
    assert_eq!(decide.join().unwrap(), (0, true), "abriu, protegeu, cancelou as pernas e fechou");
    drop(entra);
    envia.join().unwrap();
}

#[test]
fn latencia_fila_de_envio_preserva_ordem_e_termina_ao_desconectar() {
    for janela in [Duration::ZERO, ACORDADA, ENVIO_EXPERIMENTAL] {
        let (canal, rx) = channel();
        let (fim, concluiu) = channel();
        let t = thread::spawn(move || {
            let mut ids = Vec::new();
            enviar(rx, janela, |o| ids.push(o.nasceu));
            fim.send(ids).unwrap();
        });
        for nasceu in 0..1024 {
            if nasceu % 256 == 0 {
                thread::sleep(Duration::from_millis(3));
            }
            canal.send(Ordem { nasceu, o: Saida::Comando(Comando::Consultar { r: nasceu as u64 }) }).unwrap();
        }
        drop(canal);
        let ids = concluiu.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(ids, (0..1024).collect::<Vec<_>>());
        t.join().unwrap();
    }
}

#[test]
fn painel_informa_a_versao_do_pacote() {
    assert_eq!(rtrader::retrato::VERSAO, concat!("RTrader ", env!("CARGO_PKG_VERSION")));
}
