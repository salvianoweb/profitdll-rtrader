//! A gravacao dos livros: a unica coisa do dia que nao se baixa depois. Longe do caminho da ordem, na propria thread: a cada 20 ms
//! le os 50 niveis de quem mudou e grava so' o que mudou. A' noite `ferramentas/livro_para_parquet.py` vira o `bookdepth` de sempre.
//!
//! O arquivo: "RTLIVRO1" e os registros `casa u8 | marcas u8 | ns i64 | mascara compra u64 | mascara venda u64 | niveis mudados`,
//! cada nivel `preco em passos i32 | quantidade u32 | ofertas u16`; o bit k da mascara = o nivel k mudou; quantidade 0 = nao existe.
//! A casa e' a ordem do contrato no nome do arquivo: os tres do motor e, depois, os que so' se gravam (`so_gravar.txt`).

use crate::dll::{Nivel, CONEXAO, LIVROS};
use crate::mesa::Ns;
use crate::tipos::*;
use std::io::Write;
use std::sync::atomic::Ordering::Relaxed;
use std::time::Duration;

pub const CABECALHO: &[u8; 8] = b"RTLIVRO1";
pub const NIVEIS: usize = 50;
const CADA: Duration = Duration::from_millis(20);

/// Quanto esperar ate' a proxima leitura: a leitura e' da mesma DLL que entrega os negocios e nunca a ocupa mais de 5% do tempo.
pub fn pausa(leitura: Duration) -> Duration {
    (leitura * 19).clamp(CADA, Duration::from_secs(1))
}

/// O passo em que o preco se grava, pelo comeco do nome (o mesmo no conversor). O do juro serve a qualquer vencimento.
fn passo(ticker: &str) -> f64 {
    match ticker.get(..3) {
        Some("WIN" | "IND") => 5.0,
        Some("WDO" | "DOL") => 0.5,
        Some("BIT") => 20.0,
        _ => 0.001,
    }
}

/// Os contratos de que so' se grava o livro, um por linha (`#` comenta). `IND` e `DOL` sozinhos vao no vencimento do WIN e do WDO do dia.
pub fn so_gravar(texto: &str, do_motor: &[String; N_ATIVOS]) -> Vec<String> {
    let mut v: Vec<String> = vec![];
    for linha in texto.lines() {
        let t = match linha.split('#').next().unwrap_or("").trim().trim_start_matches('\u{feff}').to_uppercase() {
            t if t.is_empty() => continue,
            t if t == "IND" => format!("IND{}", &do_motor[Ativo::Win as usize][3..]),
            t if t == "DOL" => format!("DOL{}", &do_motor[Ativo::Wdo as usize][3..]),
            t => t,
        };
        // o nome vai no do arquivo, separado por `_`
        if t.chars().all(|c| c.is_ascii_alphanumeric()) && !v.contains(&t) && !do_motor.contains(&t) && v.len() < LIVROS - N_ATIVOS {
            v.push(t);
        }
    }
    v
}

type Lado50 = [(i32, u32, u16); NIVEIS];

pub struct Livros<W: Write> {
    f: W,
    /// de cada casa: o passo do preco e o ultimo retrato gravado
    casas: Vec<(f64, [Lado50; 2])>,
    pub gravados: u64,
    /// os que sairam inteiros so' na 2a leitura, ou nem nela
    pub relidos: u64,
}

/// O retrato e' de um instante so'? Um lado fora de ordem, ou a compra no preco da venda fora do leilao = lido no meio de uma mudanca.
fn inteiro(lados: [&[Nivel]; 2]) -> bool {
    let ordem = |l: &[Nivel], s: f64| l.windows(2).all(|x| (x[0].preco - x[1].preco) * s > 0.0);
    let cruza = matches!((lados[0].first(), lados[1].first()), (Some(c), Some(v)) if c.preco >= v.preco);
    let leilao = lados.iter().any(|l| l.iter().any(|n| n.marcas & 1 != 0));
    leilao || ordem(lados[0], 1.0) && ordem(lados[1], -1.0) && !cruza
}

impl<W: Write> Livros<W> {
    pub fn novo(mut f: W, tickers: &[String]) -> std::io::Result<Livros<W>> {
        f.write_all(CABECALHO)?;
        Ok(Livros { f, casas: tickers.iter().map(|t| (passo(t), [[(0, 0, 0); NIVEIS]; 2])).collect(), gravados: 0, relidos: 0 })
    }

    /// Um retrato do livro; igual ao anterior, nada grava.
    pub fn retrato(&mut self, casa: usize, t: Ns, lados: [&[Nivel]; 2]) -> std::io::Result<()> {
        let (passo, antes) = &mut self.casas[casa];
        let mut mascara = [0u64; 2];
        let mut corpo = Vec::with_capacity(256);
        let mut teorico = 0u8;
        for (k, novo) in lados.iter().enumerate() {
            for (i, antes) in antes[k].iter_mut().enumerate() {
                let x = novo.get(i).map_or((0, 0, 0), |n| {
                    teorico |= (n.marcas & 1) as u8;
                    ((n.preco / *passo).round() as i32, n.qtd.clamp(0, u32::MAX as i64) as u32, n.ofertas.min(u16::MAX as u32) as u16)
                });
                if x != *antes {
                    *antes = x;
                    mascara[k] |= 1 << i;
                    corpo.extend_from_slice(&x.0.to_le_bytes());
                    corpo.extend_from_slice(&x.1.to_le_bytes());
                    corpo.extend_from_slice(&x.2.to_le_bytes());
                }
            }
        }
        if mascara == [0, 0] {
            return Ok(());
        }
        self.gravados += 1;
        self.f.write_all(&[casa as u8, teorico])?;
        self.f.write_all(&t.to_le_bytes())?;
        self.f.write_all(&mascara[0].to_le_bytes())?;
        self.f.write_all(&mascara[1].to_le_bytes())?;
        self.f.write_all(&corpo)
    }

    /// Uma volta: le os livros que mudaram (`ler` = a DLL). Devolve quantos leu. O que nao sai inteiro se le de novo na hora; se um
    /// nivel falha de novo, nada se grava e ele fica para a volta seguinte.
    pub fn volta(&mut self, mut ler: impl FnMut(usize, u8, &mut [Nivel]) -> Option<usize>, agora: Ns) -> std::io::Result<u64> {
        let mut lidos = 0;
        let mut b = [[Nivel::default(); NIVEIS]; 2];
        for casa in 0..self.casas.len() {
            if CONEXAO.livro_novo[casa].swap(false, Relaxed) {
                let mut n = None;
                for vez in 0..2 {
                    n = ler(casa, 0, &mut b[0]).zip(ler(casa, 1, &mut b[1]));
                    if n.is_some_and(|(c, v)| inteiro([&b[0][..c], &b[1][..v]])) {
                        break;
                    }
                    self.relidos += (vez == 0) as u64;
                }
                match n {
                    Some((c, v)) => self.retrato(casa, agora, [&b[0][..c], &b[1][..v]])?,
                    None => CONEXAO.livro_novo[casa].store(true, Relaxed),
                }
                lidos += 1;
            }
        }
        Ok(lidos)
    }

    pub fn descarregar(&mut self) -> std::io::Result<()> {
        self.f.flush()
    }
}

#[cfg(test)]
mod testes {
    use super::*;
    use std::sync::Mutex;

    /// As marcas dos livros sao do programa inteiro: os testes que as usam andam um de cada vez.
    static MARCAS: Mutex<()> = Mutex::new(());

    fn nomes() -> [String; 4] {
        ["WING27", "WDOF27", "BITF27", "DI1F29"].map(String::from)
    }

    #[test]
    fn a_leitura_lenta_espaca_as_seguintes() {
        let em = |us: u64| pausa(Duration::from_micros(us)).as_micros() as u64;
        assert_eq!((em(0), em(200), em(1_000)), (20_000, 20_000, 20_000));
        assert_eq!((em(2_000), em(10_000), em(500_000)), (38_000, 190_000, 1_000_000), "5% do tempo, no maximo 1 s");
    }

    #[test]
    fn o_livro_lido_no_meio_de_uma_mudanca_se_le_de_novo() {
        let _um = MARCAS.lock().unwrap_or_else(|e| e.into_inner());
        let n = |preco: f64| Nivel { preco, qtd: 1, ofertas: 1, ..Default::default() };
        let bom = [vec![n(100.0), n(80.0)], vec![n(120.0), n(140.0)]];
        assert!(inteiro([&bom[0], &bom[1]]) && inteiro([&[], &bom[1]]));
        assert!(!inteiro([&[n(100.0), n(100.0)], &bom[1]]) && !inteiro([&[n(120.0)], &bom[1]]), "o nivel repetido e o cruzado");
        assert!(inteiro([&[Nivel { marcas: 1, ..n(120.0) }], &bom[1]]), "no leilao o cruzado e' assim mesmo");

        // cada leitura devolve um par de lados; `None` = a DLL falhou num nivel
        type Leitura = Option<[Vec<Nivel>; 2]>;
        let roda = |leituras: Vec<Leitura>| {
            let mut v = Vec::new();
            let mut l = Livros::novo(&mut v, &nomes()[..3]).unwrap();
            let feitas = std::cell::Cell::new(0);
            CONEXAO.livro_novo[Ativo::Bit as usize].store(true, Relaxed);
            l.volta(|casa, lado, out| {
                assert_eq!(casa, Ativo::Bit as usize);
                let k = feitas.get() / 2;
                feitas.set(feitas.get() + 1);
                let x = &leituras[k].as_ref()?[lado as usize];
                out[..x.len()].clone_from_slice(x);
                Some(x.len())
            }, 7).unwrap();
            let r = (l.gravados, l.relidos, feitas.get() / 2);
            (r, CONEXAO.livro_novo[Ativo::Bit as usize].swap(false, Relaxed))
        };
        let torto = [vec![n(120.0)], vec![n(120.0)]];
        assert_eq!(roda(vec![Some(bom.clone())]), ((1, 0, 1), false));
        assert_eq!(roda(vec![Some(torto.clone()), Some(bom.clone())]), ((1, 1, 2), false));
        assert_eq!(roda(vec![Some(torto.clone()), Some(torto)]), ((1, 1, 2), false), "torto duas vezes: e' o que a DLL tem, grava");
        assert_eq!(roda(vec![None, Some(bom)]), ((1, 1, 2), false));
        assert_eq!(roda(vec![None, None]), ((0, 1, 2), true), "falhou duas vezes: nada se grava e fica para a volta seguinte");
    }

    #[test]
    fn so_o_que_mudou_vai_ao_arquivo() {
        let mut v = Vec::new();
        let n = |preco: f64, qtd: i64, ofertas: u32| Nivel { preco, qtd, ofertas, ..Default::default() };
        let mut l = Livros::novo(&mut v, &nomes()).unwrap();
        let (c, d) = ([n(170_000.0, 10, 3), n(169_995.0, 7, 2)], [n(170_005.0, 4, 1)]);
        l.retrato(0, 1000, [&c, &d]).unwrap();
        l.retrato(0, 2000, [&c, &d]).unwrap();
        l.retrato(0, 3000, [&c[..1], &[n(170_005.0, 5, 1)]]).unwrap();
        l.retrato(3, 4000, [&[n(14.555, 900, 12)], &[]]).unwrap(); // o juro, na casa dele
        assert_eq!(l.gravados, 3, "o igual nao se grava");
        let hex: String = v[8..].iter().map(|b| format!("{b:02x}")).collect();
        // o mesmo texto esta' no teste do conversor (ferramentas/livro_para_parquet.py --teste)
        assert_eq!(hex, "0000e80300000000000003000000000000000100000000000000d0840000\
                         0a0000000300cf84000007000000\
                         0200d1840000040000000100\
                         0000b80b000000000000020000000000000001000000000000000000000000000000\
                         0000d1840000050000000100\
                         0300a00f00000000000001000000000000000000000000000000\
                         db380000840300000c00".replace(' ', ""));
    }

    #[test]
    fn de_quais_contratos_so_se_grava_o_livro() {
        let motor = ["WING27", "WDOF27", "BITF27"].map(String::from);
        let texto = "\u{feff}# pedido dos estudos\r\nIND\r\n DOL  # cheio\r\n\r\ndi1f28\r\nDI1F28\r\nWING27\r\nDI1 F29\r\nDI1F35";
        assert_eq!(so_gravar(texto, &motor), ["INDG27", "DOLF27", "DI1F28", "DI1F35"], "repetido, do motor e nome que nao e' nome: fora");
        assert!(so_gravar("", &motor).is_empty(), "sem o arquivo, so' os tres de sempre");
        let muitos: String = (10..60).map(|k| format!("DI1F{k}\n")).collect();
        assert_eq!(so_gravar(&muitos, &motor).len(), LIVROS - N_ATIVOS);
        assert_eq!(["WINJ27", "INDJ27", "WDOF27", "DOLF27", "BITF27", "DI1F35", "X"].map(passo), [5.0, 5.0, 0.5, 0.5, 20.0, 0.001, 0.001]);
    }

    #[test]
    fn cada_casa_se_le_no_seu_lugar() {
        let _um = MARCAS.lock().unwrap_or_else(|e| e.into_inner());
        let mut v = Vec::new();
        let mut l = Livros::novo(&mut v, &nomes()).unwrap();
        CONEXAO.livro_novo[3].store(true, Relaxed);
        let mut lidas = vec![];
        l.volta(|casa, lado, out| {
            lidas.push((casa, lado));
            out[0] = Nivel { preco: 14.55 + lado as f64 * 0.005, qtd: 5, ofertas: 1, ..Default::default() };
            Some(1)
        }, 9).unwrap();
        assert_eq!((lidas, l.gravados), (vec![(3, 0), (3, 1)], 1));
    }
}
