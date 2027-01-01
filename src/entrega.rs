//! Quanto cada negocio do WIN leva da bolsa ate' aqui, e quanto disso foi atras do livro ordem a ordem: a DLL entrega um aviso de cada
//! vez, e o negocio que tem o livro na frente espera. So' medida: nada decide por ela. Quem conta e' a thread da DLL; quem le, a ronda.

use crate::mesa::Ns;
use crate::relogio::hms;
use crate::tipos::Ms;
use std::sync::atomic::{AtomicI64, AtomicU32, Ordering::Relaxed};

/// Dois avisos mais perto que isto sao da mesma leva.
const COLADO: Ns = 300_000;
/// O relogio da bolsa pode estar a' frente do daqui: a conta do atraso comeca antes do zero.
const ANTES: Ms = 100;
const CASAS: usize = 2048;

pub struct Entrega {
    /// quando comecou a leva do livro, e o ultimo aviso dela
    leva: [AtomicI64; 2],
    /// quantos negocios em cada ms de atraso
    atrasos: [AtomicU32; CASAS],
    /// a espera atras do livro (ns): a soma, a pior e quando
    soma: AtomicI64,
    pior: AtomicI64,
    pior_em: AtomicI64,
}

impl Entrega {
    pub const fn nova() -> Entrega {
        Entrega { leva: [const { AtomicI64::new(0) }; 2], atrasos: [const { AtomicU32::new(0) }; CASAS], soma: AtomicI64::new(0),
                  pior: AtomicI64::new(0), pior_em: AtomicI64::new(0) }
    }

    /// Chegou um aviso do livro ordem a ordem.
    #[inline]
    pub fn oferta(&self, t: Ns) {
        if t - self.leva[1].load(Relaxed) > COLADO {
            self.leva[0].store(t, Relaxed);
        }
        self.leva[1].store(t, Relaxed);
    }

    /// Chegou um negocio do WIN, com a hora que a bolsa lhe deu.
    #[inline]
    pub fn negocio(&self, t: Ns, da_bolsa: Ms) {
        let ms = (t / 1_000_000 - da_bolsa + ANTES).clamp(0, CASAS as Ms - 1);
        self.atrasos[ms as usize].fetch_add(1, Relaxed);
        if t - self.leva[1].load(Relaxed) > COLADO {
            return;
        }
        let espera = t - self.leva[0].load(Relaxed);
        self.soma.fetch_add(espera, Relaxed);
        if espera > self.pior.load(Relaxed) {
            self.pior.store(espera, Relaxed);
            self.pior_em.store(t, Relaxed);
        }
    }

    /// O que dizer do que chegou desde a ultima vez; nada, sem negocio nenhum.
    pub fn linha(&self) -> Option<String> {
        let casas: Vec<u64> = self.atrasos.iter().map(|x| x.swap(0, Relaxed) as u64).collect();
        let (soma, pior) = (self.soma.swap(0, Relaxed), self.pior.swap(0, Relaxed));
        let n: u64 = casas.iter().sum();
        // o menor atraso que cobre esta parte dos negocios
        let ate = |parte: f64| {
            let (falta, mut ja) = ((n as f64 * parte).ceil() as u64, 0);
            let k = casas.iter().position(|x| {
                ja += x;
                ja >= falta
            }).unwrap_or(0);
            format!("{}{}", k as Ms - ANTES, if k == CASAS - 1 { " ou mais" } else { "" })
        };
        (n > 0).then(|| {
            let livro = if pior == 0 { String::new() } else {
                format!("; atras do livro de ofertas, em ms: {:.3} em media, a pior {:.1} as {}", soma as f64 / n as f64 / 1e6, pior as f64 / 1e6,
                        hms(self.pior_em.load(Relaxed) / 1_000_000))
            };
            format!("{n} negocios do WIN; da bolsa ate' aqui, em ms: metade ate' {}, 99% ate' {}, o pior {}{livro}", ate(0.5), ate(0.99), ate(1.0))
        })
    }
}

/// O que chegou de um ativo: a hora do ultimo aviso, e os negocios de cada segundo. Conta a thread da DLL; le, a ronda.
pub struct Chegada {
    ultimo: AtomicI64,
    negocios: AtomicU32,
    velhos: AtomicU32,
    pior: AtomicI64,
}
/// O negocio que leva mais que isto da bolsa ate' aqui chegou velho.
const VELHO: Ms = 500;

impl Chegada {
    pub const fn nova() -> Chegada {
        Chegada { ultimo: AtomicI64::new(0), negocios: AtomicU32::new(0), velhos: AtomicU32::new(0), pior: AtomicI64::new(0) }
    }
    #[inline]
    pub fn falou(&self, t: Ns) {
        self.ultimo.store(t, Relaxed);
    }
    /// Chegou um negocio, `atraso` ms depois da hora que a bolsa lhe deu.
    #[inline]
    pub fn negocio(&self, t: Ns, atraso: Ms) {
        self.falou(t);
        self.negocios.fetch_add(1, Relaxed);
        self.velhos.fetch_add((atraso > VELHO) as u32, Relaxed);
        self.pior.fetch_max(atraso, Relaxed);
    }
    pub fn quando(&self) -> Ns {
        self.ultimo.load(Relaxed)
    }
    /// Os negocios desde a ultima vez, quantos chegaram velhos, e o pior atraso em ms. A conta recomeca.
    pub fn tira(&self) -> (u32, u32, Ms) {
        (self.negocios.swap(0, Relaxed), self.velhos.swap(0, Relaxed), self.pior.swap(0, Relaxed))
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    const MS: Ns = 1_000_000;
    /// 16/12/2026 10:00:00
    const T0: Ns = 1_797_426_000_000 * MS;

    #[test]
    fn a_espera_e_a_leva_do_livro_que_vem_colada_no_negocio() {
        let e = Entrega::nova();
        assert_eq!(e.linha(), None, "sem negocio, nada a dizer");
        // sem livro nenhum: 20 ms da bolsa ate' aqui, e nada atras do livro
        e.negocio(T0, T0 / MS - 20);
        // uma leva de 2 ms do livro (um aviso a cada 0,1 ms), e o negocio colado nela
        let t = T0 + 1_000 * MS;
        for k in 0..=20 {
            e.oferta(t + k * 100_000);
        }
        e.negocio(t + 2_060_000, t / MS - 30);
        // a mesma leva, mas o negocio so' veio meio ms depois: nao estava na fila
        e.negocio(t + 2_500_000, t / MS - 30);
        // um aviso sozinho nao faz esperar
        e.oferta(T0 + 5_000 * MS);
        e.negocio(T0 + 5_000 * MS + 4_000, T0 / MS + 5_000 - 25);
        let l = e.linha().unwrap();
        assert_eq!(l, format!("4 negocios do WIN; da bolsa ate' aqui, em ms: metade ate' 25, 99% ate' 32, o pior 32; atras do livro de ofertas, em ms: \
                               0.516 em media, a pior 2.1 as {}", hms((t + 2_060_000) / MS)));
        assert_eq!(e.linha(), None, "a conta recomeca");
    }

    #[test]
    fn a_chegada_de_cada_ativo_se_conta_por_segundo() {
        let c = Chegada::nova();
        for ms in [20, 499, 501, 2_200, -12] {
            c.negocio(T0, ms);
        }
        assert_eq!((c.quando(), c.tira()), (T0, (5, 2, 2_200)));
        assert_eq!(c.tira(), (0, 0, 0), "a conta recomeca");
        c.falou(T0 + MS);
        assert_eq!((c.quando(), c.tira()), (T0 + MS, (0, 0, 0)), "um aviso do livro tambem e' sinal de vida");
    }

    #[test]
    fn o_relogio_adiantado_e_o_atraso_enorme_ficam_nas_pontas() {
        let e = Entrega::nova();
        e.negocio(T0, T0 / MS + 12); // a hora da bolsa a' frente da daqui
        e.negocio(T0, T0 / MS + 5_000);
        e.negocio(T0, T0 / MS - 60_000);
        let l = e.linha().unwrap();
        // sem o livro na frente, nada a dizer dele
        assert_eq!(l, "3 negocios do WIN; da bolsa ate' aqui, em ms: metade ate' -12, 99% ate' 1947 ou mais, o pior 1947 ou mais");
    }
}
