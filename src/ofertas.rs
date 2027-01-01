//! O livro ordem a ordem: cada oferta que entra, muda ou sai, com a corretora e o numero dela, e o preco teorico do leilao. E' so'
//! para os estudos: nada daqui chega a quem decide. O aviso da DLL empacota e volta; quem grava e' uma thread so' disto. A' noite
//! `ferramentas/livro_para_parquet.py` vira o `offerbook` e o `precoteorico` de sempre.
//!
//! O arquivo: "RTOFERT1" e registros de 48 bytes: `chegou em ns i64 | a hora da oferta em ms i64 | o numero dela i64 | preco f64 |
//! quantidade i32 | corretora i32 | posicao i32 | acao u8 | lado u8 | marcas u8 | casa u8`. A casa e' a ordem do contrato no nome do
//! arquivo. No preco teorico, a quantidade vai no lugar do numero.

use crate::mesa::Ns;
use crate::relogio::{aaaammdd, dia_de_aaaammdd, hms};
use crate::tipos::N_ATIVOS;
use std::io::Write;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

pub const CABECALHO: &[u8; 8] = b"RTOFERT1";
pub const TAMANHO: usize = 48;

/// A acao: 0 entra, 1 muda, 2 sai, 3 saem dali em diante (as da DLL), e estas.
pub const INTEIRO: u8 = 4; // uma linha do livro inteiro
pub const TEORICO: u8 = 100;
pub const PERDIDAS: u8 = 101; // o numero diz quantos avisos nao couberam na fila desde o registro anterior

/// As marcas: o que a DLL diz que veio, a pagina do livro inteiro, e a hora que nao se entende.
pub const COM_PRECO: u8 = 1;
pub const COM_QTD: u8 = 2;
pub const COM_HORA: u8 = 4;
pub const COM_NUMERO: u8 = 8;
pub const COM_CORRETORA: u8 = 16;
pub const ULTIMA: u8 = 32;
pub const PRIMEIRA: u8 = 64;
pub const HORA_ESTRANHA: u8 = 128;
/// A hora que nao veio, ou que nao se entende.
pub const SEM_HORA: i64 = i64::MIN;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Oferta {
    pub chegou: Ns,
    pub hora: i64,
    pub numero: i64,
    pub preco: f64,
    pub qtd: i32,
    pub corretora: i32,
    pub posicao: i32,
    pub acao: u8,
    pub lado: u8,
    pub marcas: u8,
    pub casa: u8,
}

impl Oferta {
    pub fn bytes(&self) -> [u8; TAMANHO] {
        let mut b = [0; TAMANHO];
        b[..8].copy_from_slice(&self.chegou.to_le_bytes());
        b[8..16].copy_from_slice(&self.hora.to_le_bytes());
        b[16..24].copy_from_slice(&self.numero.to_le_bytes());
        b[24..32].copy_from_slice(&self.preco.to_le_bytes());
        b[32..36].copy_from_slice(&self.qtd.to_le_bytes());
        b[36..40].copy_from_slice(&self.corretora.to_le_bytes());
        b[40..44].copy_from_slice(&self.posicao.to_le_bytes());
        b[44..].copy_from_slice(&[self.acao, self.lado, self.marcas, self.casa]);
        b
    }
}

/// O que o aviso da DLL entrega a' gravacao.
#[derive(Debug, PartialEq)]
pub enum Veio {
    Uma(Oferta),
    /// uma pagina do livro inteiro, como a DLL a manda
    Pagina { chegou: Ns, casa: u8, lado: u8, bytes: Vec<u8> },
}

/// "DD/MM/AAAA HH:MM:SS.mmm" em ms desde 1970, sem fuso: a hora escrita, e nao um instante. O que nao volta igual nao serve.
pub fn hora(letras: impl IntoIterator<Item = u16>) -> Option<i64> {
    let (mut v, mut n) = ([0u16; 23], 0);
    for x in letras {
        *v.get_mut(n)? = x;
        n += 1;
    }
    if n < v.len() || [(2, b'/'), (5, b'/'), (10, b' '), (13, b':'), (16, b':'), (19, b'.')].iter().any(|&(i, s)| v[i] != s as u16) {
        return None;
    }
    let num = |i: usize, j: usize| v[i..j].iter().try_fold(0, |s, &c| (48..58).contains(&c).then(|| s * 10 + c as i64 - 48));
    let (h, m, s, ms) = (num(11, 13)?, num(14, 16)?, num(17, 19)?, num(20, 23)?);
    let data = num(6, 10)? * 10_000 + num(3, 5)? * 100 + num(0, 2)?;
    let dia = dia_de_aaaammdd(data);
    (aaaammdd(dia) == data && h < 24 && m < 60 && s < 60).then_some((((dia * 24 + h) * 60 + m) * 60 + s) * 1000 + ms)
}

/// A hora de uma oferta e a marca dela.
pub fn hora_e_marca(letras: impl IntoIterator<Item = u16> + Clone) -> (i64, u8) {
    match hora(letras.clone()) {
        Some(h) => (h, 0),
        None => (SEM_HORA, if letras.into_iter().next().is_some() { HORA_ESTRANHA } else { 0 }),
    }
}

/// As ofertas de uma pagina: `quantas i32 | tamanho i32`, cada uma `preco f64 | quantidade i64 | corretora i32 | numero i64 | n u16 |
/// n letras da hora`, e no fim as marcas u32 (1 = a ultima pagina, 2 = a primeira). `None` = nao cabe no que veio: nada dela vale.
fn pagina(chegou: Ns, casa: u8, lado: u8, b: &[u8]) -> Option<Vec<Oferta>> {
    fn le<const N: usize>(b: &[u8], i: usize) -> Option<[u8; N]> {
        b.get(i..i + N)?.try_into().ok()
    }
    let fim = b.len().checked_sub(4).filter(|n| *n >= 8)?;
    let (b, da_pagina) = (&b[..fim], u32::from_le_bytes(le(b, fim)?));
    let todas = COM_PRECO | COM_QTD | COM_NUMERO | COM_CORRETORA | if da_pagina & 1 != 0 { ULTIMA } else { 0 } | if da_pagina & 2 != 0 { PRIMEIRA } else { 0 };
    let (mut v, mut i) = (vec![], 8);
    for posicao in 0..i32::from_le_bytes(le(b, 0)?) {
        let n = u16::from_le_bytes(le(b, i + 28)?) as usize;
        let (hora, estranha) = hora_e_marca(b.get(i + 30..i + 30 + n)?.iter().map(|x| *x as u16));
        v.push(Oferta { chegou, hora, numero: i64::from_le_bytes(le(b, i + 20)?), preco: f64::from_le_bytes(le(b, i)?),
                        qtd: i64::from_le_bytes(le(b, i + 8)?).clamp(i32::MIN as i64, i32::MAX as i64) as i32,
                        corretora: i32::from_le_bytes(le(b, i + 16)?), posicao, acao: INTEIRO, lado,
                        marcas: todas | estranha | if n > 0 { COM_HORA } else { 0 }, casa });
        i += 30 + n;
    }
    Some(v)
}

/// A fila de precos de um contrato, como quem le o arquivo a refaz. As saidas e as mudancas vem so' com a posicao: um aviso que falte entorta
/// tudo dali em diante, e as ofertas novas passam a cair fora da ordem de preco. Serve so' para saber disso, sem a hora nem o silencio.
#[derive(Default)]
pub struct Fila {
    /// a compra e a venda, da pior para a melhor (a posicao da DLL conta da melhor, e e' perto dela que quase tudo muda)
    lados: [Vec<f64>; 2],
    /// as fora de lugar desde o ultimo livro inteiro, e quando chegou a primeira
    pub tortas: u64,
    pub desde: Ns,
    /// quantos livros inteiros chegaram ate' o fim, e quando foi o ultimo
    pub inteiros: u64,
    pub inteiro_em: Ns,
    /// de que lados a ultima pagina ja' veio
    acabou: [bool; 2],
}

/// Com tantas fora de lugar, faltou aviso: num pregao inteiro sem falta nao ha' nenhuma.
pub const TORTAS: u64 = 5;

impl Fila {
    fn uma(&mut self, o: &Oferta) {
        // torta, nao ha' o que acompanhar ate' o livro inteiro
        if self.tortas >= TORTAS {
            return;
        }
        let Some(l) = self.lados.get_mut(o.lado as usize) else { return };
        let (n, p) = (l.len(), usize::try_from(o.posicao).unwrap_or(usize::MAX));
        let em_ordem = |pior: f64, melhor: f64| if o.lado == 0 { pior <= melhor } else { pior >= melhor };
        let certa = match o.acao {
            0 if p <= n => {
                let k = n - p;
                l.insert(k, o.preco);
                (k == 0 || em_ordem(l[k - 1], o.preco)) && (k == n || em_ordem(o.preco, l[k + 1]))
            }
            1 => p < n,
            2 if p < n => {
                l.remove(n - 1 - p);
                true
            }
            3 if p < n => {
                l.truncate(n - 1 - p);
                true
            }
            _ => false,
        };
        if !certa {
            self.tortas += 1;
            if self.tortas == 1 {
                self.desde = o.chegou;
            }
        }
    }

    /// Uma pagina do livro inteiro, da pior para a melhor. A primeira comeca o lado de novo; os dois vem juntos.
    fn pagina(&mut self, chegou: Ns, lado: u8, ofertas: &[Oferta], marcas: u32) {
        let Some(l) = self.lados.get_mut(lado as usize) else { return };
        if marcas & 2 != 0 {
            l.clear();
            self.acabou[lado as usize] = false;
            self.tortas = 0;
        }
        l.extend(ofertas.iter().map(|o| o.preco));
        if marcas & 1 != 0 {
            self.acabou[lado as usize] = true;
            if self.acabou == [true; 2] {
                self.acabou = [false; 2];
                self.inteiros += 1;
                self.inteiro_em = chegou;
            }
        }
    }
}

/// As paginas do livro inteiro que nao se entenderam desde a subida, para quem vigia.
pub static PAGINAS_RUINS: AtomicU64 = AtomicU64::new(0);

pub struct Ofertas<W: Write> {
    f: W,
    pub gravadas: u64,
    pub paginas_ruins: u64,
    /// como este arquivo se le: noutro arquivo a fila comeca vazia, e torta ate' o livro inteiro
    pub filas: [Fila; N_ATIVOS],
}

impl<W: Write> Ofertas<W> {
    pub fn novo(mut f: W) -> std::io::Result<Ofertas<W>> {
        f.write_all(CABECALHO)?;
        Ok(Ofertas { f, gravadas: 0, paginas_ruins: 0, filas: Default::default() })
    }

    pub fn grava(&mut self, v: Veio) -> std::io::Result<()> {
        match v {
            Veio::Uma(o) => {
                if let Some(f) = self.filas.get_mut(o.casa as usize).filter(|_| o.acao < INTEIRO) {
                    f.uma(&o);
                }
                self.uma(&o)
            }
            Veio::Pagina { chegou, casa, lado, bytes } => match pagina(chegou, casa, lado, &bytes) {
                Some(v) => {
                    let marcas = bytes.last_chunk().map_or(0, |b| u32::from_le_bytes(*b));
                    if let Some(f) = self.filas.get_mut(casa as usize) {
                        f.pagina(chegou, lado, &v, marcas);
                    }
                    v.iter().try_for_each(|o| self.uma(o))
                }
                None => {
                    self.paginas_ruins += 1;
                    PAGINAS_RUINS.fetch_add(1, Relaxed);
                    Ok(())
                }
            },
        }
    }
    fn uma(&mut self, o: &Oferta) -> std::io::Result<()> {
        self.gravadas += 1;
        self.f.write_all(&o.bytes())
    }

    pub fn descarregar(&mut self) -> std::io::Result<()> {
        self.f.flush()
    }
}

/// O pedido do livro ordem a ordem a' DLL, quando o operador muda o ajuste. Se foi ele que derrubou o programa, cada subida o pediria e
/// cairia de novo: depois de duas quedas, o motor segue sem ele. O outro pedido e' o `Renovar`.
pub struct Pedido {
    com: i64,
    segura: bool,
}

impl Pedido {
    /// `quedas`: quantas vezes o `subir.bat` ja' subiu de novo um programa que caiu.
    pub fn novo(quedas: u32) -> Pedido {
        Pedido { com: 0, segura: quedas >= 2 }
    }

    /// `pede` fala com a DLL. Devolve o que dizer no registro, se algo mudou.
    pub fn muda(&mut self, quer: i64, pede: impl FnOnce(usize) -> Result<(), String>) -> Option<String> {
        if quer == self.com {
            return None;
        }
        self.com = quer;
        if std::mem::take(&mut self.segura) {
            return Some("*** o programa caiu 2 vezes nesta subida: sigo sem gravar, que o motor vem primeiro. Para tentar de novo, \
                         livro_de_ofertas 0 e depois 2 ***".into());
        }
        Some(match pede(quer as usize) {
            Ok(()) => format!("gravado, ordem a ordem: {}", ["nenhum", "WIN", "WIN e WDO"][quer.clamp(0, 2) as usize]),
            Err(e) => format!("*** a DLL recusou ({e}): falta na gravacao, e o pregao segue ***"),
        })
    }
}

/// O pedido de um livro inteiro novo, quando faltaram avisos. O servidor de cotacao as vezes deixa de mandar uns segundos de um ativo, sem
/// dizer: a DLL renova sozinha o livro por preco, e este fica torto ate' alguem pedir. O livro inteiro
/// ocupa a DLL por uns 50 ms: so' se pede com a conta parada, espacado, e poucas vezes.
#[derive(Default)]
pub struct Renovar {
    vistos: u64,
    torta: Option<Ns>,
    pedido: Ns,
    /// desde o ultimo livro inteiro, e desde a subida
    vezes: u8,
    no_dia: u8,
    desistiu: bool,
}

pub const ENTRE_PEDIDOS: Ns = 60_000_000_000;
pub const VEZES: u8 = 3;
pub const NO_DIA: u8 = 20;

impl Renovar {
    /// `parada`: a conta sem posicao e sem ordem viva. `pede` larga o livro deste contrato e o assina de novo. Devolve o que dizer no registro.
    pub fn olha(&mut self, t: Ns, f: &Fila, parada: bool, pede: impl FnOnce() -> Result<(), String>) -> Option<String> {
        let h = |t: Ns| hms(t / 1_000_000);
        let veio = f.inteiros > self.vistos;
        self.vistos = f.inteiros;
        if veio {
            (self.vezes, self.desistiu) = (0, false);
            if let Some(desde) = self.torta.take() {
                return Some(format!("o livro inteiro chegou as {}: a gravacao esta' certa de novo; antes disso, torta desde as {}", h(f.inteiro_em), h(desde)));
            }
        }
        if f.tortas < TORTAS {
            return None;
        }
        let nova = self.torta.is_none();
        let desde = h(*self.torta.get_or_insert(f.desde));
        if self.vezes > 0 && t - self.pedido < ENTRE_PEDIDOS {
            return None;
        }
        if self.vezes >= VEZES || self.no_dia >= NO_DIA {
            let quanto = if self.vezes >= VEZES { format!("{VEZES} vezes e nao adiantou") } else { format!("{NO_DIA} vezes desde a subida") };
            return (!std::mem::replace(&mut self.desistiu, true))
                .then(|| format!("*** a gravacao segue torta desde as {desde}: pedi o livro inteiro {quanto}; nao peco mais ***"));
        }
        if !parada {
            return nova.then(|| format!("*** faltaram avisos do servidor: a gravacao esta' torta desde as {desde}; peco o livro inteiro com a conta parada ***"));
        }
        (self.pedido, self.vezes, self.no_dia) = (t, self.vezes + 1, self.no_dia + 1);
        Some(match pede() {
            Ok(()) => format!("*** faltaram avisos do servidor: a gravacao esta' torta desde as {desde}; pedi o livro inteiro ***"),
            Err(e) => format!("*** a gravacao esta' torta desde as {desde}, e a DLL recusou o livro inteiro ({e}) ***"),
        })
    }
}

/// Leva ao disco o que chega, ate' `acabou`, e chama `a_cada_volta` com as filas de agora. O arquivo so' nasce com o primeiro aviso.
pub fn gravar<W: Write>(de: &Receiver<Veio>, na_fila: &AtomicI64, acabou: &AtomicBool, mut a_cada_volta: impl FnMut(&[Fila; N_ATIVOS]),
                        mut abre: impl FnMut() -> std::io::Result<W>) -> std::io::Result<()> {
    let (mut arq, mut disco) = (None::<Ofertas<W>>, Instant::now());
    let nenhuma = Default::default();
    loop {
        a_cada_volta(arq.as_ref().map_or(&nenhuma, |a| &a.filas));
        // lido antes de esvaziar a fila: o que chegou ate' a hora de acabar ainda vai
        let fim = acabou.load(Relaxed);
        while let Ok(v) = de.try_recv() {
            na_fila.fetch_sub(1, Relaxed);
            let a = match &mut arq {
                Some(a) => a,
                None => arq.insert(Ofertas::novo(abre()?)?),
            };
            a.grava(v)?;
        }
        if fim || disco.elapsed() >= Duration::from_secs(5) {
            if let Some(a) = &mut arq {
                a.descarregar()?;
            }
            disco = Instant::now();
        }
        if fim {
            return Ok(());
        }
        // de tempos em tempos, e nao a cada aviso: acordar esta thread custaria a' da DLL
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[cfg(test)]
mod testes {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::sync::mpsc::channel;

    fn letras(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    /// Uma pagina como a DLL a manda.
    fn da_dll(ofertas: &[(f64, i64, i32, i64, &str)], marcas: u32) -> Vec<u8> {
        let mut c = vec![];
        for o in ofertas {
            c.extend_from_slice(&o.0.to_le_bytes());
            c.extend_from_slice(&o.1.to_le_bytes());
            c.extend_from_slice(&o.2.to_le_bytes());
            c.extend_from_slice(&o.3.to_le_bytes());
            c.extend_from_slice(&(o.4.len() as u16).to_le_bytes());
            c.extend_from_slice(o.4.as_bytes());
        }
        let mut b = (ofertas.len() as i32).to_le_bytes().to_vec();
        b.extend_from_slice(&(c.len() as i32 + 12).to_le_bytes());
        b.extend(c);
        b.extend_from_slice(&marcas.to_le_bytes());
        b
    }

    #[test]
    fn a_hora_escrita_vai_e_volta() {
        let h = |s: &str| hora(letras(s));
        assert_eq!(h("16/12/2026 08:58:00.100"), Some(1_797_411_480_100));
        assert_eq!(h("01/01/1990 00:00:00.000"), Some(631_152_000_000), "a que a DLL manda quando a oferta sai");
        assert_eq!(h("30/12/1899 00:00:00.000"), Some(-2_209_161_600_000));
        for ruim in ["", "17/12/2026", "16/12/2026 08:58:00", "31/02/2026 10:00:00.000", "00/00/0000 00:00:00.000", "17/13/2026 10:00:00.000",
                     "17/12/2026 24:00:00.000", "17/12/2026 10:60:00.000", "17-12-2026 10:00:00.000", "17/12/2026 10:00:00.0000", "aa/bb/cccc dd:ee:ff.ggg"] {
            assert_eq!(h(ruim), None, "{ruim:?}");
        }
        assert_eq!(hora_e_marca(letras("")), (SEM_HORA, 0), "a que nao veio nao e' estranha");
        assert_eq!(hora_e_marca(letras("ontem")), (SEM_HORA, HORA_ESTRANHA));
        assert_eq!(hora_e_marca(letras("01/01/1990 00:00:00.001")), (631_152_000_001, 0));
    }

    /// O mesmo texto esta' na prova do conversor (`ferramentas/livro_para_parquet.py --teste`).
    #[test]
    fn o_registro_e_o_que_o_conversor_le() {
        let com = COM_PRECO | COM_QTD | COM_HORA | COM_NUMERO;
        let mut v = Vec::new();
        let mut o = Ofertas::novo(&mut v).unwrap();
        let entra = Oferta { chegou: 1_797_422_280_113_000_000, hora: 1_797_411_480_100, numero: 7_000_000_000_001, preco: 167_680.0, qtd: 10,
                             corretora: 114, posicao: 302, acao: 0, lado: 1, marcas: com | COM_CORRETORA, casa: 0 };
        o.grava(Veio::Uma(entra)).unwrap();
        o.grava(Veio::Uma(Oferta { chegou: 1_797_422_280_136_300_000, hora: 631_152_000_000, posicao: 167, acao: 2, marcas: com, casa: 1,
                                   qtd: -813, ..Default::default() })).unwrap();
        o.grava(Veio::Pagina { chegou: 7, casa: 1, lado: 1, bytes: da_dll(&[(5123.5, 4, 3, 99, "16/12/2026 08:58:00.100"), (5124.0, 1, 0, 0, "")], 3) }).unwrap();
        o.grava(Veio::Uma(Oferta { chegou: 8, preco: 167_065.0, numero: 75_880, acao: TEORICO, ..Default::default() })).unwrap();
        o.grava(Veio::Uma(Oferta { chegou: 9, numero: 12, acao: PERDIDAS, ..Default::default() })).unwrap();
        assert_eq!((o.gravadas, o.paginas_ruins), (6, 0));
        assert_eq!((&v[..8], v.len()), (&CABECALHO[..], 8 + 6 * TAMANHO));
        let hex: String = v[8..].iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(hex, HEX.replace([' ', '\n'], ""));
    }
    const HEX: &str = "
        400e82650abaf11824a2127ea2010000017083d05d06000000000000007804410a000000720000002e01000000011f00
        e095e5660abaf118003c97f39200000000000000000000000000000000000000d3fcffff00000000a700000002000f01
        070000000000000024a2127ea20100006300000000000000000000008003b44004000000030000000000000004017f01
        070000000000000000000000000000800000000000000000000000000004b44001000000000000000100000004017b01
        08000000000000000000000000000000682801000000000000000000c864044100000000000000000000000064000000
        090000000000000000000000000000000c00000000000000000000000000000000000000000000000000000065000000";

    /// Um disco que se pode encher.
    #[derive(Clone, Default)]
    struct Disco(Rc<RefCell<(Vec<u8>, bool)>>);
    impl Write for Disco {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            let mut d = self.0.borrow_mut();
            if d.1 {
                return Err(std::io::Error::other("cheio"));
            }
            d.0.extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn depois_de_duas_quedas_a_subida_nao_pede_o_livro() {
        // o que se pede a' DLL, e o que se diz, quando o ajuste passa por estes valores
        let passa = |quedas, ajustes: &[i64]| {
            let (mut p, pedidos) = (Pedido::novo(quedas), RefCell::new(vec![]));
            let mut pede = |q: &i64| {
                p.muda(*q, |n| {
                    pedidos.borrow_mut().push(n);
                    Ok(())
                })
            };
            let disse: Vec<String> = ajustes.iter().filter_map(&mut pede).collect();
            (pedidos.into_inner(), disse)
        };
        // a subida de todo dia: pede uma vez, e de novo so' quando o ajuste muda
        let (pedidos, disse) = passa(0, &[0, 0, 2, 2, 1, 0]);
        assert_eq!(pedidos, [2, 1, 0]);
        assert_eq!(disse, ["gravado, ordem a ordem: WIN e WDO", "gravado, ordem a ordem: WIN", "gravado, ordem a ordem: nenhum"]);
        // caiu uma vez: pode ter sido qualquer coisa
        assert_eq!(passa(1, &[2]).0, [2]);
        // caiu duas: nao pede mais, e diz; o operador que mudar o ajuste tenta de novo
        let (pedidos, disse) = passa(2, &[0, 2, 2, 0, 2]);
        assert_eq!(pedidos, [0, 2], "pediria a cada subida, e cairia em todas");
        assert!(disse[0].contains("caiu 2 vezes"), "{}", disse[0]);
        // a DLL que recusa: diz o que falta, e nao insiste
        let mut p = Pedido::novo(0);
        let disse = p.muda(2, |_| Err("WDO: -1".into())).unwrap();
        assert!(disse.contains("WDO: -1") && p.muda(2, |_| unreachable!()).is_none(), "{disse}");
    }

    #[test]
    fn a_thread_que_grava() {
        let (manda, de) = channel();
        let (na_fila, acabou) = (AtomicI64::new(0), AtomicBool::new(true));
        let vem = |n: i64| for k in 0..n {
            manda.send(Veio::Uma(Oferta { chegou: k, ..Default::default() })).unwrap();
            na_fila.fetch_add(1, Relaxed);
        };
        let nunca = || -> std::io::Result<Disco> { panic!("sem aviso nenhum o arquivo nao nasce") };
        gravar(&de, &na_fila, &acabou, |_| (), nunca).unwrap();

        // o que ja' esperava na hora de acabar ainda vai ao disco
        let d = Disco::default();
        vem(3);
        gravar(&de, &na_fila, &acabou, |_| (), || Ok(d.clone())).unwrap();
        assert_eq!((d.0.borrow().0.len(), na_fila.load(Relaxed)), (8 + 3 * TAMANHO, 0));

        // quem pede o livro ve a fila de precos do arquivo aberto
        let (d, mut tortas) = (Disco::default(), vec![]);
        for _ in 0..3 {
            na_fila.fetch_add(1, Relaxed);
            manda.send(Veio::Uma(Oferta { acao: 2, posicao: 9, ..Default::default() })).unwrap();
        }
        acabou.store(false, Relaxed);
        gravar(&de, &na_fila, &acabou, |f| {
            tortas.push(f[0].tortas);
            acabou.store(tortas.len() == 2, Relaxed);
        }, || Ok(d.clone())).unwrap();
        assert_eq!(tortas, [0, 3], "a primeira volta e' antes do arquivo");

        // o disco cheio: diz, e a tentativa seguinte abre outro arquivo e leva o que ficou na fila
        let (cheio, novo) = (Disco::default(), Disco::default());
        cheio.0.borrow_mut().1 = true;
        vem(3);
        assert_eq!(gravar(&de, &na_fila, &acabou, |_| (), || Ok(cheio.clone())).unwrap_err().to_string(), "cheio");
        gravar(&de, &na_fila, &acabou, |_| (), || Ok(novo.clone())).unwrap();
        assert_eq!((novo.0.borrow().0.len(), na_fila.load(Relaxed)), (8 + 2 * TAMANHO, 0), "perde so' o que tentava gravar");

        // com o pregao correndo, grava enquanto chega, e volta quando acaba
        acabou.store(false, Relaxed);
        std::thread::scope(|s| {
            let (na_fila, acabou, manda) = (&na_fila, &acabou, manda.clone());
            s.spawn(move || {
                for k in 0..200 {
                    na_fila.fetch_add(1, Relaxed);
                    manda.send(Veio::Uma(Oferta { chegou: k, ..Default::default() })).unwrap();
                    if k % 20 == 0 {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                }
                acabou.store(true, Relaxed);
            });
            let d = Disco::default();
            let mut voltas = 0;
            gravar(&de, na_fila, acabou, |_| voltas += 1, || Ok(d.clone())).unwrap();
            assert!(voltas > 1, "quem pede o livro a' DLL olha o ajuste a cada volta");
            let b = &d.0.borrow().0;
            let chegou: Vec<i64> = b[8..].chunks(TAMANHO).map(|r| i64::from_le_bytes(r[..8].try_into().unwrap())).collect();
            assert!(chegou.iter().copied().eq(0..200), "todos, na ordem");
        });
        assert_eq!(na_fila.load(Relaxed), 0);
    }

    /// (acao, lado, posicao, preco) no WIN, na hora `chegou`.
    fn aviso(chegou: Ns, (acao, lado, posicao, preco): (u8, u8, i32, f64)) -> Veio {
        Veio::Uma(Oferta { chegou, acao, lado, posicao, preco, ..Default::default() })
    }
    /// O livro inteiro do WIN, da pior para a melhor, uma pagina por lado.
    fn inteiro(o: &mut Ofertas<Vec<u8>>, chegou: Ns, compra: &[f64], venda: &[f64]) {
        for (lado, precos) in [(1u8, venda), (0, compra)] {
            let v: Vec<_> = precos.iter().map(|p| (*p, 1, 3, 9, "")).collect();
            o.grava(Veio::Pagina { chegou, casa: 0, lado, bytes: da_dll(&v, 3) }).unwrap();
        }
    }

    #[test]
    fn a_fila_sabe_quando_faltou_aviso() {
        let mut o = Ofertas::novo(Vec::new()).unwrap();
        // os dois lados crescem da melhor (posicao 0) para a pior; as iguais ficam juntas
        let abre = [(0, 0, 0, 100.0), (0, 0, 0, 105.0), (0, 0, 2, 95.0), (0, 0, 1, 105.0), (0, 1, 0, 120.0), (0, 1, 0, 110.0), (0, 1, 1, 115.0), (0, 1, 3, 130.0)];
        for (k, a) in abre.into_iter().enumerate() {
            o.grava(aviso(k as Ns, a)).unwrap();
        }
        assert_eq!((&o.filas[0].lados, o.filas[0].tortas), (&[vec![95.0, 100.0, 105.0, 105.0], vec![130.0, 120.0, 115.0, 110.0]], 0));
        // muda a quantidade; sai uma do meio; o negocio leva as duas melhores
        for a in [(1, 0, 3, 0.0), (2, 1, 1, 0.0), (3, 0, 1, 0.0)] {
            o.grava(aviso(20, a)).unwrap();
        }
        assert_eq!((&o.filas[0].lados, o.filas[0].tortas), (&[vec![95.0, 100.0], vec![130.0, 120.0, 110.0]], 0));
        // o preco teorico e as perdidas nao sao da fila; o WDO tem a dele
        o.grava(Veio::Uma(Oferta { acao: TEORICO, posicao: 50, ..Default::default() })).unwrap();
        o.grava(Veio::Uma(Oferta { acao: PERDIDAS, posicao: 50, ..Default::default() })).unwrap();
        o.grava(Veio::Uma(Oferta { acao: 0, casa: 1, preco: 5.0, ..Default::default() })).unwrap();
        assert_eq!((o.filas[0].tortas, &o.filas[1].lados[0], o.filas[1].tortas), (0, &vec![5.0], 0));

        // cada jeito de nao caber conta uma: melhor que a de cima, pior que a de baixo (nos dois lados), e a posicao que nao existe
        let tortos = [(0, 0, 1, 101.0), (0, 0, 0, 99.0), (0, 1, 1, 109.0), (0, 1, 0, 111.0), (0, 0, 3, 1.0), (1, 0, 2, 0.0), (2, 0, 2, 0.0), (3, 0, 2, 0.0), (2, 0, -1, 0.0)];
        for a in tortos {
            let mut o = Ofertas::novo(Vec::new()).unwrap();
            inteiro(&mut o, 5, &[95.0, 100.0], &[130.0, 120.0, 110.0]);
            o.grava(aviso(77, a)).unwrap();
            assert_eq!((o.filas[0].tortas, o.filas[0].desde), (1, 77), "{a:?}");
        }
        // torta de vez, para de acompanhar (a memoria nao cresce) e guarda a hora da primeira, ate' o livro inteiro
        for k in 0..50 {
            o.grava(aviso(100 + k, (2, 0, 40, 0.0))).unwrap();
        }
        o.grava(aviso(200, (0, 0, 0, 100.0))).unwrap();
        let f = &o.filas[0];
        assert_eq!((f.tortas, f.desde, f.lados[0].len(), f.inteiros), (TORTAS, 100, 2, 0));
        inteiro(&mut o, 300, &[90.0, 95.0], &[120.0]);
        let f = &o.filas[0];
        assert_eq!((f.tortas, f.inteiros, f.inteiro_em, &f.lados), (0, 1, 300, &[vec![90.0, 95.0], vec![120.0]]));
        // o livro inteiro vem em varias paginas, e um lado pode acabar antes do outro
        for (lado, precos, marcas) in [(1u8, &[130.0, 125.0][..], 2), (0, &[80.0], 2), (1, &[120.0], 1), (0, &[85.0, 90.0], 0), (0, &[95.0], 1)] {
            assert_eq!(o.filas[0].inteiros, 1, "so' acaba com a ultima dos dois lados");
            let v: Vec<_> = precos.iter().map(|p| (*p, 1, 3, 9, "")).collect();
            o.grava(Veio::Pagina { chegou: 400, casa: 0, lado, bytes: da_dll(&v, marcas) }).unwrap();
        }
        let f = &o.filas[0];
        assert_eq!((f.inteiros, &f.lados), (2, &[vec![80.0, 85.0, 90.0, 95.0], vec![130.0, 125.0, 120.0]]));
        // o livro vazio, como vem antes das 08:55
        inteiro(&mut o, 500, &[], &[]);
        assert_eq!((o.filas[0].inteiros, o.filas[0].tortas, o.filas[0].lados[0].len()), (3, 0, 0));
    }

    #[test]
    fn quando_se_pede_o_livro_inteiro_de_novo() {
        const S: Ns = 1_000_000_000;
        let pedidos = std::cell::Cell::new(0);
        let pede = || {
            pedidos.set(pedidos.get() + 1);
            Ok(())
        };
        let torta = |inteiros| Fila { tortas: TORTAS, desde: 10 * S, inteiros, ..Default::default() };
        let certa = |inteiros| Fila { inteiros, inteiro_em: 99 * S, ..Default::default() };

        // certa, ou quase: nada
        let mut r = Renovar::default();
        assert_eq!(r.olha(S, &certa(1), true, pede), None, "o livro inteiro da subida nao e' novidade");
        assert_eq!(r.olha(S, &Fila { tortas: TORTAS - 1, ..certa(1) }, true, pede), None);
        assert_eq!(pedidos.get(), 0);

        // torta com posicao ou ordem: diz uma vez, e espera
        let disse = r.olha(11 * S, &torta(1), false, pede).unwrap();
        assert!(disse.contains("torta desde as 21:00:10.000") && disse.contains("com a conta parada"), "{disse}");
        assert_eq!((r.olha(12 * S, &torta(1), false, pede), pedidos.get()), (None, 0));
        // parou: pede ja', e uma vez so'
        let disse = r.olha(13 * S, &torta(1), true, pede).unwrap();
        assert!(disse.contains("pedi o livro inteiro") && disse.contains("21:00:10.000"), "{disse}");
        assert_eq!((r.olha(14 * S, &torta(1), true, pede), r.olha(13 * S + ENTRE_PEDIDOS - 1, &torta(1), true, pede), pedidos.get()), (None, None, 1));
        // chegou: diz de quando a quando faltou, e a proxima vez e' do zero
        let disse = r.olha(100 * S, &certa(2), true, pede).unwrap();
        assert!(disse.contains("chegou as 21:01:39.000") && disse.contains("desde as 21:00:10.000"), "{disse}");
        assert_eq!(r.olha(101 * S, &certa(2), true, pede), None);
        assert!(r.olha(102 * S, &torta(2), true, pede).is_some());
        assert_eq!(pedidos.get(), 2);

        // nao veio: insiste, espacado, e desiste dizendo uma vez
        let mut t = 102 * S;
        for _ in 1..VEZES {
            t += ENTRE_PEDIDOS;
            assert!(r.olha(t, &torta(2), true, pede).unwrap().contains("pedi o livro"));
        }
        assert_eq!(pedidos.get(), 1 + VEZES as i32);
        t += ENTRE_PEDIDOS;
        assert!(r.olha(t, &torta(2), true, pede).unwrap().contains("3 vezes e nao adiantou; nao peco mais"));
        assert_eq!((r.olha(t + ENTRE_PEDIDOS, &torta(2), true, pede), pedidos.get()), (None, 1 + VEZES as i32));

        // a que entorta logo depois de cada livro inteiro nao passa do limite da subida (uma volta entorta, a outra chega: acaba na que entorta)
        let (mut r, mut disse) = (Renovar::default(), vec![]);
        pedidos.set(0);
        for k in 0..4 * NO_DIA as u64 - 1 {
            disse.extend(r.olha(k as Ns * 2 * ENTRE_PEDIDOS, &torta(k), true, pede));
        }
        assert_eq!(pedidos.get(), NO_DIA as i32);
        assert!(disse.last().unwrap().contains("20 vezes desde a subida; nao peco mais"), "{disse:?}");

        // a DLL que recusa: diz, e tenta de novo um minuto depois
        let mut r = Renovar::default();
        assert!(r.olha(S, &torta(0), true, || Err("WIN: -1".into())).unwrap().contains("recusou o livro inteiro (WIN: -1)"));
        assert!(r.olha(S + ENTRE_PEDIDOS, &torta(0), true, pede).is_some());
        // outro arquivo (o disco encheu): a conta dos livros inteiros volta ao zero, e isso nao e' um livro que chegou
        let mut r = Renovar::default();
        assert_eq!(r.olha(S, &certa(5), true, pede), None);
        assert!(r.olha(2 * S, &torta(0), true, pede).unwrap().contains("pedi o livro inteiro"));
        // o mesmo com um pedido no ar: o arquivo novo comeca vazio, e nao se diz que ficou certo
        let mut r = Renovar::default();
        assert!(r.olha(S, &torta(5), true, pede).unwrap().contains("pedi o livro inteiro"));
        assert_eq!(r.olha(2 * S, &Fila::default(), true, pede), None, "nenhum livro inteiro chegou");
        assert!(r.olha(3 * S, &certa(1), true, pede).unwrap().contains("certa de novo"));
    }

    #[test]
    fn a_pagina_do_livro_inteiro() {
        let duas = [(167_680.0, 10, 114, 7_000_000_000_001, "16/12/2026 08:58:00.100"), (167_685.0, -1, 3, 5, "")];
        let p = pagina(77, 0, 1, &da_dll(&duas, 1)).unwrap();
        let todas = COM_PRECO | COM_QTD | COM_NUMERO | COM_CORRETORA | ULTIMA;
        assert_eq!(p, [Oferta { chegou: 77, hora: 1_797_411_480_100, numero: 7_000_000_000_001, preco: 167_680.0, qtd: 10, corretora: 114, posicao: 0,
                                acao: INTEIRO, lado: 1, marcas: todas | COM_HORA, casa: 0 },
                       Oferta { chegou: 77, hora: SEM_HORA, numero: 5, preco: 167_685.0, qtd: -1, corretora: 3, posicao: 1, acao: INTEIRO, lado: 1,
                                marcas: todas, casa: 0 }]);
        assert_eq!(pagina(77, 0, 0, &da_dll(&duas[..1], 2)).unwrap()[0].marcas & (ULTIMA | PRIMEIRA), PRIMEIRA);
        assert_eq!(pagina(77, 0, 0, &da_dll(&[], 3)), Some(vec![]), "o livro vazio");

        // a que diz ter mais do que veio nao vale, em nenhum corte
        let inteira = da_dll(&duas, 1);
        for corte in 0..inteira.len() {
            assert_eq!(pagina(77, 0, 1, &inteira[..corte]), None, "cortada em {corte}");
        }
        let mut mente = inteira.clone();
        mente[0] = 3;
        assert_eq!(pagina(77, 0, 1, &mente), None);
        mente[..4].copy_from_slice(&i32::MAX.to_le_bytes());
        assert_eq!(pagina(77, 0, 1, &mente), None, "sem reservar o que ela diz ter");
        mente[..4].copy_from_slice(&(-1i32).to_le_bytes());
        assert_eq!(pagina(77, 0, 1, &mente), Some(vec![]));

        let mut o = Ofertas::novo(Vec::new()).unwrap();
        o.grava(Veio::Pagina { chegou: 1, casa: 0, lado: 0, bytes: inteira[..40].to_vec() }).unwrap();
        assert_eq!((o.gravadas, o.paginas_ruins), (0, 1), "conta e segue");
        assert!(PAGINAS_RUINS.load(Relaxed) >= 1, "e quem vigia fica sabendo");
    }
}
