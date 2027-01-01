//! A rajada: o segundo mais cheio de negocios, de cada 5 min e desde a subida, lido dos contadores da DLL uma vez por segundo.

use crate::mesa::Ns;
use crate::relogio::hms;
use crate::tipos::*;

const S: Ns = 1_000_000_000;
const JANELA: Ns = 300 * S;

#[derive(Default)]
pub struct Rajadas {
    antes: Option<(Ns, [u64; N_ATIVOS])>,
    desde: Ns,
    /// negocios por segundo (a soma e cada ativo) e quando
    pico: (u64, [u64; N_ATIVOS], Ns),
    maior: (u64, Ns),
}

impl Rajadas {
    /// Os contadores de agora. Devolve o que dizer quando fecham 5 min com algum negocio.
    pub fn conta(&mut self, t: Ns, n: [u64; N_ATIVOS]) -> Option<String> {
        let Some((quando, antes)) = self.antes else {
            (self.antes, self.desde) = (Some((t, n)), t);
            return None;
        };
        let dt = t - quando;
        if dt < S * 9 / 10 {
            return None; // o retrato saiu antes da hora: o segundo ainda nao fechou
        }
        self.antes = Some((t, n));
        let por_s: [u64; N_ATIVOS] = std::array::from_fn(|i| (n[i].saturating_sub(antes[i]) as f64 * S as f64 / dt as f64).round() as u64);
        let soma = por_s.iter().sum();
        if soma > self.pico.0 {
            self.pico = (soma, por_s, t);
        }
        if soma > self.maior.0 {
            self.maior = (soma, t);
        }
        if t - self.desde < JANELA {
            return None;
        }
        self.desde = t;
        let (soma, cada, quando) = std::mem::take(&mut self.pico);
        let as_ = |t: Ns| hms(t / 1_000_000)[..8].to_string();
        (soma > 0).then(|| format!("em 5 min, o segundo mais cheio teve {soma} negocios as {} (WIN {} / WDO {} / BIT {}); desde a subida, {} as {}",
                                   as_(quando), cada[0], cada[1], cada[2], self.maior.0, as_(self.maior.1)))
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn o_segundo_mais_cheio() {
        let mut r = Rajadas::default();
        let t0 = 1_798_000_000 * S; // qualquer dia; a hora sai do proprio t
        assert_eq!(r.conta(t0, [100, 0, 0]), None);
        let mut n = [100, 0, 0];
        let mut linha = None;
        for k in 1..=300 {
            n[0] += if k == 7 { 3000 } else { 90 };
            n[1] += (k == 7) as u64 * 14;
            assert_eq!(r.conta(t0 + k * S - S / 2, [u64::MAX; 3]), None, "meio segundo nao conta");
            linha = r.conta(t0 + k * S, n);
            assert_eq!(linha.is_some(), k == 300);
        }
        let as_ = |k: Ns| hms((t0 + k * S) / 1_000_000)[..8].to_string();
        assert_eq!(linha.take().unwrap(), format!("em 5 min, o segundo mais cheio teve 3014 negocios as {0} (WIN 3000 / WDO 14 / BIT 0); desde a subida, 3014 as {0}", as_(7)));
        // a janela seguinte recomeca e a maior fica; sem negocio nenhum, nada a dizer
        for k in 301..=600 {
            n[0] += (k == 400) as u64 * 50;
            linha = r.conta(t0 + k * S, n);
        }
        let l = linha.unwrap();
        assert!(l.contains("teve 50 negocios") && l.ends_with(&format!("3014 as {}", as_(7))), "{l}");
        assert!((601..=900).all(|k| r.conta(t0 + k * S, n).is_none()));
    }
}
