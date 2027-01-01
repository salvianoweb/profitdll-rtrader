//! O motor rodando: quem recebe, quem decide e quem envia, cada um na sua thread.
//!
//!   aviso da DLL -> fila -> [decide: a unica dona do nucleo] -> fila -> [envia: a unica que chama a corretora]
//!
//! O aviso da DLL so' empacota e volta (a DLL nunca espera por nos), e quem decide nunca espera a corretora. As duas threads
//! ficam acordadas por um instante depois de cada evento, porque acordar custa dezenas de microssegundos; sem evento, dormem.

use crate::atraso::Atraso;
use crate::comandos::{Comandos, Externo, Mundo};
use crate::json::J;
use crate::mesa::{Fato, Ns};
use crate::nucleo::Nucleo;
use crate::tipos::*;
use crate::relogio::hms;
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub enum Entrada {
    /// quando chegou da DLL, e o que chegou
    Evento(Ns, Evento),
    /// um pedido do MCP e por onde responder
    Pedido(J, Sender<J>),
    /// qualquer outra coisa que precise do nucleo (o preparo da manha, a retomada, o retrato do painel)
    Fazer(Box<dyn FnOnce(&mut Nucleo, &mut Comandos, Ns, &mut Vec<Comando>, &mut Vec<Fato>) + Send>),
    Parar,
}

/// O que sai para a corretora, com a hora em que chegou o aviso que o causou.
pub struct Ordem {
    pub nasceu: Ns,
    pub o: Saida,
}
pub enum Saida {
    Comando(Comando),
    Externo(Externo),
}

/// Quantos casos em cada faixa de tempo (potencias de 2 ns): de graca o bastante para medir todo evento do dia.
#[derive(Clone, Copy, Default, Debug)]
pub struct Tempos {
    faixas: [u64; 32],
    pub n: u64,
    pub pior: Ns,
    /// quando foi a pior (0 = quem mede nao disse)
    pub pior_em: Ns,
}

impl Tempos {
    #[inline]
    pub fn mais(&mut self, ns: Ns) {
        let ns = ns.max(1);
        self.faixas[(63 - ns.leading_zeros() as usize).min(31)] += 1;
        self.n += 1;
        self.pior = self.pior.max(ns);
    }
    /// O mesmo, guardando a hora da pior.
    #[inline]
    pub fn mais_em(&mut self, ns: Ns, t: Ns) {
        if ns > self.pior {
            self.pior_em = t;
        }
        self.mais(ns);
    }
    /// O teto da faixa em que cai a fracao `p` dos casos.
    pub fn ate(&self, p: f64) -> Ns {
        let alvo = (self.n as f64 * p).ceil() as u64;
        let mut soma = 0;
        for (k, x) in self.faixas.iter().enumerate() {
            soma += x;
            if soma >= alvo {
                return (2 << k as Ns).min(self.pior);
            }
        }
        self.pior
    }
}

/// Quanto cada evento esperou na fila de quem decide, desde a subida (para o painel).
pub static ESPERA: Mutex<Tempos> = Mutex::new(Tempos { faixas: [0; 32], n: 0, pior: 0, pior_em: 0 });

/// A pior espera num trecho do caminho desde a ultima vez que se perguntou: quanto, quando, e fazendo o que (`FAZENDO`). So' medida.
pub struct Pior {
    ns: AtomicI64,
    em: AtomicI64,
    que: AtomicUsize,
}
impl Pior {
    pub const fn nova() -> Pior {
        Pior { ns: AtomicI64::new(0), em: AtomicI64::new(0), que: AtomicUsize::new(0) }
    }
    #[inline]
    pub fn mais(&self, ns: Ns, em: Ns, que: usize) {
        if ns > self.ns.load(Relaxed) {
            self.ns.store(ns, Relaxed);
            self.em.store(em, Relaxed);
            self.que.store(que, Relaxed);
        }
    }
    pub fn olha(&self) -> Option<(Ns, Ns, usize)> {
        Some((self.ns.load(Relaxed), self.em.load(Relaxed), self.que.load(Relaxed))).filter(|x| x.0 > 0)
    }
    /// O mesmo, e a conta recomeca.
    pub fn tira(&self) -> Option<(Ns, Ns, usize)> {
        let x = self.olha();
        self.ns.store(0, Relaxed);
        x
    }
}
/// Dentro do aviso da DLL (ate' por na fila), na fila (do aviso a quem decide), e decidindo.
pub static NO_AVISO: Pior = Pior::nova();
pub static NA_FILA: Pior = Pior::nova();
pub static DECIDINDO: Pior = Pior::nova();
pub const FAZENDO: [&str; 7] = ["um negocio", "o livro", "um aviso da conta", "uma oferta", "um comando", "o retrato ou um pedido de dentro", "so' o relogio"];

/// Em que `FAZENDO` cai o que chegou.
#[inline]
fn fazendo(e: &Result<Entrada, RecvTimeoutError>) -> usize {
    match e {
        Ok(Entrada::Evento(_, Evento::Negocio(..))) => 0,
        Ok(Entrada::Evento(_, Evento::Topo(..))) => 1,
        Ok(Entrada::Evento(_, Evento::Tempo)) | Err(_) => 6,
        Ok(Entrada::Evento(..)) => 2,
        Ok(Entrada::Pedido(..)) => 4,
        Ok(Entrada::Fazer(_) | Entrada::Parar) => 5,
    }
}

/// `[NO_AVISO, NA_FILA, DECIDINDO]` numa frase.
pub fn dos_piores(v: [Option<(Ns, Ns, usize)>; 3]) -> String {
    let nome = ["dentro do aviso da DLL", "na fila", "decidindo"];
    let um = |i: usize| match v[i] {
        Some((ns, em, que)) => format!("{} {:.1} ms as {} ({})", nome[i], ns as f64 / 1e6, hms(em / 1_000_000), FAZENDO[que.min(6)]),
        None => format!("{} nada", nome[i]),
    };
    format!("o pior destes 5 min: {}, {}, {}", um(0), um(1), um(2))
}

/// Quanto tempo fica acordada depois do ultimo evento.
pub const ACORDADA: Duration = Duration::from_micros(200);
const COM_URGENCIA: Duration = Duration::from_millis(2);
const SEM_URGENCIA: Duration = Duration::from_millis(50);

/// Espera o proximo: acordada ate' `ate`, depois dormindo no maximo `dorme`.
#[inline]
pub fn proximo<T>(rx: &Receiver<T>, ate: Instant, dorme: Duration) -> Result<T, RecvTimeoutError> {
    loop {
        match rx.try_recv() {
            Ok(x) => return Ok(x),
            Err(TryRecvError::Disconnected) => return Err(RecvTimeoutError::Disconnected),
            Err(TryRecvError::Empty) => {}
        }
        // Confere a fila entre grupos de pausas. O prazo e o sono continuam iguais.
        for _ in 0..4 {
            std::hint::spin_loop();
        }
        if Instant::now() >= ate {
            return rx.recv_timeout(dorme);
        }
    }
}

/// A thread que decide. Volta quando mandam parar ou quando quem recebe acabou.
pub fn decidir(n: &mut Nucleo, c: &mut Comandos, atraso: &mut Atraso, rx: Receiver<Entrada>, envia: Sender<Ordem>,
               acordada_por: Duration, agora: impl Fn() -> Ns, mut contar: impl FnMut(Ns, &Fato, &Nucleo)) -> Tempos {
    let mut espera = Tempos::default();
    let (mut out, mut fatos, mut fora) = (Vec::with_capacity(32), Vec::with_capacity(32), Vec::new());
    let mut acordada = Instant::now();
    let mut ultimo_tempo = i64::MIN / 2;
    let intervalo = |n: &Nucleo| if n.urgente() { COM_URGENCIA } else { SEM_URGENCIA };
    let mut dorme = intervalo(n);
    loop {
        let e = proximo(&rx, acordada, dorme);
        let t = agora();
        let que = fazendo(&e);
        let mut nasceu = t;
        match e {
            Ok(Entrada::Evento(chegou, ev)) => {
                nasceu = chegou;
                espera.mais_em(t - chegou, t);
                NA_FILA.mais(t - chegou, t, que);
                n.evento(t, &ev, &mut out, &mut fatos);
                if let Evento::Negocio(a, x) = &ev {
                    atraso.negocio(*a, x);
                }
                acordada = Instant::now() + acordada_por;
            }
            Ok(Entrada::Pedido(j, volta)) => {
                let r = c.atender(&mut Mundo { n, agora: t, out: &mut out, fatos: &mut fatos, fora: &mut fora }, &j);
                let _ = volta.send(r);
            }
            Ok(Entrada::Fazer(f)) => f(n, c, t, &mut out, &mut fatos),
            Ok(Entrada::Parar) | Err(RecvTimeoutError::Disconnected) => return espera,
            Err(RecvTimeoutError::Timeout) => {}
        }
        if n.depois.is_some() {
            c.quando_der(&mut Mundo { n, agora: t, out: &mut out, fatos: &mut fatos, fora: &mut fora });
        }
        // o tempo passa tambem com a fila cheia: a zeragem e as repeticoes nao podem esperar uma folga
        dorme = intervalo(n);
        if t - ultimo_tempo >= dorme.as_nanos() as Ns {
            ultimo_tempo = t;
            if let Ok(mut e) = ESPERA.try_lock() {
                *e = espera;
            }
            n.evento(t, &Evento::Tempo, &mut out, &mut fatos);
            dorme = intervalo(n); // o relogio tambem muda a urgencia
        }
        for x in out.drain(..) {
            let _ = envia.send(Ordem { nasceu, o: Saida::Comando(x) });
        }
        for x in fora.drain(..) {
            let _ = envia.send(Ordem { nasceu, o: Saida::Externo(x) });
        }
        for s in n.do_sinal.drain(..) {
            atraso.enviou(s);
        }
        while let Some(m) = atraso.nova() {
            fatos.push(Fato::Atraso { ativo: m.ativo, r: m.r, dono: m.dono, papel: m.papel, faixa: m.faixa });
        }
        for f in fatos.drain(..) {
            match f {
                Fato::Executou { r, preco, .. } => atraso.executou(r, t / 1_000_000, preco),
                Fato::NaoExecutou { r, .. } => atraso.morreu(r),
                _ => {}
            }
            contar(t, &f, n);
        }
        DECIDINDO.mais(agora() - t, t, que);
    }
}

/// A thread que envia: na ordem em que foram decididos, um de cada vez.
pub fn enviar(rx: Receiver<Ordem>, acordada_por: Duration, mut corretora: impl FnMut(Ordem)) {
    let mut acordada = Instant::now();
    loop {
        match proximo(&rx, acordada, Duration::from_secs(3600)) {
            Ok(x) => corretora(x),
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => return,
        }
        acordada = Instant::now() + acordada_por;
    }
}

#[cfg(windows)]
mod sistema {
    #[link(name = "winmm")]
    extern "system" {
        fn timeBeginPeriod(ms: u32) -> u32;
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentThread() -> isize;
        fn SetThreadPriority(t: isize, p: i32) -> i32;
        fn GetCurrentProcess() -> isize;
        fn SetPriorityClass(p: isize, classe: u32) -> i32;
        fn SetProcessInformation(p: isize, classe: i32, dado: *const u32, tamanho: u32) -> i32;
        fn TerminateProcess(p: isize, codigo: u32) -> i32;
    }
    #[link(name = "ntdll")]
    extern "system" {
        fn NtSetInformationProcess(p: isize, classe: i32, dado: *const u32, tamanho: u32) -> i32;
    }
    /// A tarefa agendada nasce com tudo abaixo do normal, e o Windows tira da memoria as paginas de quem esta' assim. A CPU do
    /// motor fica acima do normal; a memoria e o disco, no normal.
    pub fn prioridade_do_motor() {
        unsafe {
            let p = GetCurrentProcess();
            SetPriorityClass(p, 0x8000);
            SetProcessInformation(p, 0, &5, 4);
            NtSetInformationProcess(p, 33, &2, 4);
        }
    }
    /// Acaba ja', sem passar pelo fim da DLL (que pode prender o processo).
    pub fn acabar(codigo: i32) -> ! {
        unsafe { TerminateProcess(GetCurrentProcess(), codigo as u32) };
        std::process::exit(codigo)
    }
    /// Quem nao esta' no caminho da ordem.
    pub fn atras_na_fila() {
        unsafe { SetThreadPriority(GetCurrentThread(), -1) };
    }
    /// A thread chamadora passa a' frente das outras quando tem o que fazer (15 = a maxima da classe normal). So' para as
    /// duas do caminho da ordem, que dormem quando nao ha' evento.
    pub fn primeira_da_fila() {
        unsafe { SetThreadPriority(GetCurrentThread(), 15) };
    }
    /// Sem isto o Windows arredonda toda espera curta para ~15 ms.
    pub fn relogio_fino() {
        unsafe { timeBeginPeriod(1) };
    }
}
#[cfg(not(windows))]
mod sistema {
    pub fn relogio_fino() {}
    pub fn primeira_da_fila() {}
    pub fn atras_na_fila() {}
    pub fn prioridade_do_motor() {}
    pub fn acabar(codigo: i32) -> ! {
        std::process::exit(codigo)
    }
}
pub use sistema::{acabar, atras_na_fila, primeira_da_fila, prioridade_do_motor, relogio_fino};

#[cfg(test)]
mod testes {
    use super::*;
    use crate::ajustes::Ajustes;
    use std::sync::mpsc::channel;

    #[test]
    fn a_pior_de_cada_trecho_diz_quando_e_fazendo_o_que() {
        let p = Pior::nova();
        assert_eq!((p.olha(), p.tira()), (None, None));
        p.mais(300, 7, 1);
        p.mais(900, 8, 2);
        p.mais(500, 9, 3);
        assert_eq!((p.olha(), p.tira()), (Some((900, 8, 2)), Some((900, 8, 2))));
        assert_eq!(p.tira(), None, "a conta recomeca");
        p.mais(1, 10, 0);
        assert_eq!(p.tira(), Some((1, 10, 0)));
        let x = dos_piores([Some((34_300_000, 53_101_937_000_000, 0)), None, Some((1_240_000, 53_101_937_000_000, 5))]);
        assert!(x.contains("dentro do aviso da DLL 34.3 ms as ") && x.contains("(um negocio)") && x.contains("na fila nada"), "{x}");
        assert!(x.contains("decidindo 1.2 ms as ") && x.contains("(o retrato"), "{x}");
    }

    #[test]
    fn o_tempo_de_decidir_se_mede_a_parte_do_da_fila() {
        let mut n = Nucleo::novo(Ajustes::default());
        let mut c = Comandos::novo(&mut n, "", true).0;
        let ((para, rx), (envia, _sai)) = (channel(), channel());
        para.send(Entrada::Fazer(Box::new(|_, _, _, _, _| std::thread::sleep(Duration::from_millis(30))))).unwrap();
        para.send(Entrada::Parar).unwrap();
        decidir(&mut n, &mut c, &mut Atraso::novo(120), rx, envia, Duration::ZERO, crate::dll::agora, |_, _, _| {});
        // a medida e' do programa inteiro: outro teste ao mesmo tempo so' pode aumenta-la
        assert!(DECIDINDO.olha().is_some_and(|x| x.0 >= 30_000_000), "{:?}", DECIDINDO.olha());
        let e = |ev| fazendo(&Ok(Entrada::Evento(0, ev)));
        assert_eq!([e(Evento::Negocio(Ativo::Win, Negocio::default())), e(Evento::Topo(Ativo::Win, 1.0, 2.0)), e(Evento::Posicao(Ativo::Win, 0, 0.0)),
                    e(Evento::Tempo), fazendo(&Ok(Entrada::Parar)), fazendo(&Err(RecvTimeoutError::Timeout))], [0, 1, 2, 6, 5, 6]);
        assert_eq!(FAZENDO.len(), 7);
    }
}
