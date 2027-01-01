//! `rtrader velocidade`: um trecho de um pregao gravado, na hora em que cada negocio chegou, pelas threads de verdade. A
//! corretora daqui executa na hora; mede-se so' o que e' nosso: do aviso da DLL ate' a chamada de envio.

use crate::ajustes::Ajustes;
use crate::atraso::Atraso;
use crate::comandos::Comandos;
use crate::fita::Fita;
use crate::mesa::Ns;
use crate::motor::{decidir, enviar, primeira_da_fila, relogio_fino, Entrada, Ordem, Saida, Tempos};
use crate::nucleo::{Nucleo, Rajada};
use crate::tipos::*;
use std::sync::mpsc::channel;
use std::thread;
use std::time::{Duration, Instant};

/// Apenas para medir com a corretora simulada. O motor permanece com ACORDADA.
pub const ENVIO_EXPERIMENTAL: Duration = Duration::from_micros(1_200);

pub struct Medido {
    pub negocios: usize,
    /// o negocio esperando a vez na fila
    pub espera: Tempos,
    /// do aviso da DLL ate' a chamada de envio
    pub reacao: Tempos,
}

/// `de`: o ms (hora da bolsa) em que o trecho comeca. Uma ordem por negocio do WIN, ate' `ordens`.
pub fn medir(f: &Fita, de: Ms, segundos: i64, ordens: i64, acordada: Duration, na_frente: bool) -> Medido {
    medir_com_esperas(f, de, segundos, ordens, acordada, acordada, na_frente)
}

/// A fila que recebe negocios e a que envia ordens podem ter janelas diferentes.
pub fn medir_com_esperas(f: &Fita, de: Ms, segundos: i64, ordens: i64, acordada: Duration,
                         acordada_envio: Duration, na_frente: bool) -> Medido {
    relogio_fino();
    let trecho: Vec<_> = f.negocios.iter().filter(|x| x.1.ms >= de && x.1.ms < de + segundos * 1000).copied().collect();
    let (entra, rx) = channel();
    let (sai, tx) = channel();
    let inicio = Instant::now();
    let base = trecho.first().map_or(0, |x| x.2);
    let agora = move || base + inicio.elapsed().as_nanos() as Ns;
    let volta = entra.clone();
    let decide = thread::spawn(move || {
        if na_frente {
            primeira_da_fila();
        }
        let mut n = Nucleo::novo(Ajustes { max_ordens_minuto: 1000, capital_alocado: 0.0, ..Ajustes::default() });
        let mut c = Comandos::novo(&mut n, "", false).0;
        n.rajada[0] = Some(Rajada { n: ordens, lado: Lado::Compra, qtd: 1, alternar: true, pos_max: 0, ate: Ns::MAX, feitas: 0, esperando: false });
        decidir(&mut n, &mut c, &mut Atraso::novo(120), rx, sai, acordada, agora, |_, _, _| {})
    });
    let envia = thread::spawn(move || {
        if na_frente {
            primeira_da_fila();
        }
        let mut t = Tempos::default();
        enviar(tx, acordada_envio, |Ordem { nasceu, o }| {
            if let Saida::Comando(Comando::Mercado { r, qtd, .. }) = o {
                t.mais(agora() - nasceu);
                let s = Situacao { executada: qtd, medio: 166_500.0, estado: EstadoOrdem::Executada };
                let _ = volta.send(Entrada::Evento(agora(), Evento::Ordem(r, s)));
            }
        });
        t
    });
    // a thread da DLL: entrega cada negocio na hora em que ele chegou naquele dia
    for (a, n, chegou) in &trecho {
        while agora() < *chegou {
            std::hint::spin_loop();
        }
        let _ = entra.send(Entrada::Evento(agora(), Evento::Negocio(*a, *n)));
    }
    thread::sleep(Duration::from_millis(50));
    let _ = entra.send(Entrada::Parar);
    let espera = decide.join().expect("a thread que decide caiu");
    Medido { negocios: trecho.len(), espera, reacao: envia.join().expect("a thread que envia caiu") }
}
