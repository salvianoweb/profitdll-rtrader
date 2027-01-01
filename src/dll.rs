//! A ProfitDLL: as estruturas, as funcoes e os avisos dela, e mais nada. Quem decide o que fazer com cada coisa e' o `vivo`.
//!
//! Duas regras: um aviso so' empacota e volta (nunca pede nada a' DLL, fora ler o proprio negocio e o topo do livro, que sao
//! leituras de memoria); e toda chamada passa por `protegido`, porque a DLL e' em Delphi e as vezes levanta uma excecao que
//! derrubaria o processo com posicao aberta.

use crate::comandos::Externo;
use crate::entrega::{Chegada, Entrega};
use crate::mesa::Ns;
use crate::motor::{Entrada, NO_AVISO};
use crate::ofertas::{hora_e_marca, Oferta, Veio, INTEIRO, PERDIDAS, TEORICO};
use crate::relogio::dia_de_aaaammdd;
use crate::tipos::*;
use std::arch::global_asm;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicI64, AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::Sender;
use std::sync::{Arc, OnceLock, RwLock, RwLockReadGuard};
use std::time::{SystemTime, UNIX_EPOCH};

pub type W = *const u16;

pub fn agora() -> Ns {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos() as Ns)
}

/// Um texto para a DLL (UTF-16 com o zero no fim); tem de viver enquanto ela o usa.
#[derive(Clone)]
pub struct Texto(Vec<u16>);
impl Texto {
    pub fn novo(s: &str) -> Texto {
        Texto(s.encode_utf16().chain([0]).collect())
    }
    pub fn p(&self) -> W {
        self.0.as_ptr()
    }
}

/// Le um texto da DLL (no maximo 4096 letras).
unsafe fn ler(p: W) -> String {
    if p.is_null() {
        return String::new();
    }
    let n = (0..4096).take_while(|&i| *p.add(i) != 0).count();
    String::from_utf16_lossy(std::slice::from_raw_parts(p, n))
}

// ------------------------------------------------------------------------------------------------ as estruturas
#[repr(C)]
#[derive(Clone, Copy)]
pub struct AtivoId {
    pub versao: u8,
    pub ticker: W,
    pub bolsa: W,
    pub feed: u8,
}
#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct AtivoRec {
    pub ticker: W,
    pub bolsa: W,
    pub feed: i32,
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct AtivoIdOut {
    versao: u8,
    ticker: *mut u16,
    n_ticker: i32,
    bolsa: *mut u16,
    n_bolsa: i32,
    feed: u8,
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct ContaId {
    pub versao: u8,
    pub corretora: i32,
    pub conta: W,
    pub sub: W,
    pub reservado: i64,
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct ContaOut {
    versao: u8,
    corretora: i32,
    conta: [u16; 100],
    n_conta: i32,
    sub: [u16; 100],
    n_sub: i32,
    reservado: i64,
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct OrdemId {
    pub versao: u8,
    pub local: i64,
    pub da_bolsa: W,
}
#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Data {
    pub ano: u16,
    pub mes: u16,
    pub semana: u16,
    pub dia: u16,
    pub hora: u16,
    pub minuto: u16,
    pub segundo: u16,
    pub ms: u16,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct NegocioDll {
    versao: u8,
    data: Data,
    numero: u32,
    preco: f64,
    qtd: i64,
    volume: f64,
    comprador: i32,
    vendedor: i32,
    tipo: u8,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Nivel {
    pub versao: u8,
    pub preco: f64,
    pub ofertas: u32,
    pub qtd: i64,
    /// bit 0 = preco teorico (leilao)
    pub marcas: u32,
}
#[repr(C)]
pub struct Envio {
    pub versao: u8,
    pub conta: ContaId,
    pub ativo: AtivoId,
    pub senha: W,
    pub tipo: u8,
    pub lado: u8,
    pub preco: f64,
    pub disparo: f64,
    pub qtd: i64,
    pub mensagem: i64,
}
#[repr(C)]
pub struct Cancelamento {
    pub versao: u8,
    pub conta: ContaId,
    pub ordem: OrdemId,
    pub senha: W,
}
#[repr(C)]
pub struct Alteracao {
    pub versao: u8,
    pub conta: ContaId,
    pub ordem: OrdemId,
    pub senha: W,
    pub preco: f64,
    pub disparo: f64,
    pub qtd: i64,
}
#[repr(C)]
struct PosicaoDll {
    versao: u8,
    conta: ContaId,
    ativo: AtivoId,
    aberta: i64,
    medio: f64,
    lado: u8,
    medio_venda: f64,
    vendido: i64,
    medio_compra: f64,
    comprado: i64,
    outras: [i64; 9],
    tipo: u8,
    evento: i64,
}
#[repr(C)]
struct Resultado {
    versao: u8,
    corretora: i32,
    ordem: OrdemId,
    mensagem: i64,
    codigo: u8,
    texto: W,
    n: i32,
}
#[repr(C)]
struct OrdemDll {
    versao: u8,
    id: OrdemId,
    conta: ContaId,
    ativo: AtivoId,
    qtd: i64,
    executada: i64,
    resta: i64,
    preco: f64,
    disparo: f64,
    medio: f64,
    lado: u8,
    tipo: u8,
    estado: u8,
    validade: u8,
    datas: [Data; 4],
    texto: W,
    evento: i64,
}
#[repr(C)]
struct OrdemOut {
    versao: u8,
    id: OrdemId,
    conta: ContaOut,
    ativo: AtivoIdOut,
    qtd: i64,
    executada: i64,
    resta: i64,
    preco: f64,
    disparo: f64,
    medio: f64,
    lado: u8,
    tipo: u8,
    estado: u8,
    validade: u8,
    datas: [Data; 4],
    texto: *mut u16,
    n_texto: i32,
    evento: i64,
}

/// Uma ordem como a corretora a mostra.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Ficha {
    pub local: i64,
    /// o nome dela na bolsa: o unico que atravessa sessoes
    pub nome: String,
    pub conta: (String, i32),
    pub ativo: Option<Ativo>,
    pub ticker: String,
    pub lado: i64,
    pub tipo: u8,
    pub qtd: i64,
    pub executada: i64,
    pub medio: f64,
    pub preco: f64,
    pub disparo: f64,
    pub estado: u8,
    pub mudou: Data,
    pub texto: String,
}

/// Os estados de ordem que nao mudam mais. Todo o resto pode executar.
pub fn estado(codigo: u8) -> Option<EstadoOrdem> {
    match codigo {
        2 => Some(EstadoOrdem::Executada),
        4 | 12 | 15 | 17 | 205 => Some(EstadoOrdem::Cancelada),
        8 | 18 | 204 => Some(EstadoOrdem::Recusada),
        200 => None, // a DLL ainda nao sabe
        _ => Some(EstadoOrdem::Viva),
    }
}

/// Os codigos com que a corretora recusa um pedido (envio, alteracao ou cancelamento).
pub fn recusou(codigo: u8) -> bool {
    matches!(codigo, 3 | 5 | 7 | 9 | 11 | 12 | 24 | 71 | 75 | 77 | 78 | 80)
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct NaConta {
    pub posicao: i64,
    pub medio: f64,
    pub compras: (i64, f64),
    pub vendas: (i64, f64),
}

/// O que a DLL diz de um contrato.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Contrato {
    pub ticker: String,
    /// AAAAMMDD do ultimo dia
    pub vence: i64,
    pub tick: f64,
    pub multiplicador: f64,
}

// ------------------------------------------------------------------------------------------------ a chamada protegida
// chamar_na_dll(funcao, arg, out) = `__try { *out = funcao(arg); return 0 } __except(1) { return codigo }` do MSVC, escrito a'
// mao: a tabela de escopo cobre a chamada e o filtro 1 captura tudo. Provado com a excecao da Delphi.
global_asm!(
    ".text",
    ".p2align 4",
    ".globl chamar_na_dll",
    ".def chamar_na_dll",
    ".scl 2",
    ".type 32",
    ".endef",
    ".seh_proc chamar_na_dll",
    "chamar_na_dll:",
    "push rbp",
    ".seh_pushreg rbp",
    "push rbx",
    ".seh_pushreg rbx",
    "sub rsp, 40",
    ".seh_stackalloc 40",
    ".seh_endprologue",
    "mov rbx, r8",
    "mov rax, rcx",
    "mov rcx, rdx",
    ".Lrt_seh_ini:",
    "call rax",
    "nop",
    ".Lrt_seh_fim:",
    "mov qword ptr [rbx], rax",
    "xor eax, eax",
    ".Lrt_seh_sai:",
    "add rsp, 40",
    "pop rbx",
    "pop rbp",
    "ret",
    ".Lrt_seh_exc:",
    "jmp .Lrt_seh_sai",
    ".seh_handler __C_specific_handler, @except",
    ".seh_handlerdata",
    ".long 1",
    ".long .Lrt_seh_ini@IMGREL",
    ".long .Lrt_seh_fim@IMGREL",
    ".long 1",
    ".long .Lrt_seh_exc@IMGREL",
    ".text",
    ".seh_endproc",
);
extern "C" {
    fn chamar_na_dll(f: usize, arg: *mut c_void, out: *mut i64) -> u32;
}

unsafe extern "system-unwind" fn trampolim<F: FnMut() -> i64>(f: *mut c_void) -> i64 {
    (*(f as *mut F))()
}

/// Roda `f` (que so' chama a DLL: nada de alocar dentro). `Err` = a excecao que escapou dela.
pub fn protegido<F: FnMut() -> i64>(mut f: F) -> Result<i64, u32> {
    let mut out = 0;
    let onde = trampolim::<F> as unsafe extern "system-unwind" fn(*mut c_void) -> i64 as usize;
    match unsafe { chamar_na_dll(onde, &mut f as *mut F as *mut c_void, &mut out) } {
        0 => Ok(out),
        e => Err(e),
    }
}

// ------------------------------------------------------------------------------------------------ as funcoes
#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryW(nome: W) -> *mut c_void;
    fn GetProcAddress(h: *mut c_void, nome: *const u8) -> *mut c_void;
    fn GetLastError() -> u32;
}

macro_rules! funcoes {
    ($($campo:ident = $nome:literal ($($t:ty),*) -> $r:ty;)*) => {
        #[derive(Clone, Copy)]
        struct Funcoes { $($campo: unsafe extern "system-unwind" fn($($t),*) -> $r,)* }
        impl Funcoes {
            unsafe fn achar(h: *mut c_void) -> Result<Funcoes, String> {
                Ok(Funcoes { $($campo: {
                    let p = GetProcAddress(h, concat!($nome, "\0").as_ptr());
                    if p.is_null() {
                        return Err(format!("a ProfitDLL nao tem a funcao {}", $nome));
                    }
                    std::mem::transmute::<*mut c_void, unsafe extern "system-unwind" fn($($t),*) -> $r>(p)
                },)* })
            }
            /// Nenhuma de verdade: devolvem 0 e nada fazem.
            #[cfg(test)]
            fn nenhuma() -> Funcoes {
                unsafe extern "system-unwind" fn nada() -> i64 {
                    0
                }
                Funcoes { $($campo: unsafe {
                    std::mem::transmute::<unsafe extern "system-unwind" fn() -> i64, unsafe extern "system-unwind" fn($($t),*) -> $r>(nada)
                },)* }
            }
        }
    };
}

/// um aviso (ponteiro para funcao nossa), ou nulo
type Cb = *const c_void;
funcoes! {
    login = "DLLInitializeLogin"(W, W, W, Cb, Cb, Cb, Cb, Cb, Cb, Cb, Cb, Cb, Cb, Cb) -> i32;
    fim = "DLLFinalize"() -> i32;
    historico_de_ordens = "SetEnabledHistOrder"(i32) -> i32;
    ao_negocio = "SetTradeCallbackV2"(Cb) -> i32;
    ao_livro = "SetPriceDepthCallback"(Cb) -> i32;
    ao_estado = "SetChangeStateTickerCallback"(Cb) -> i32;
    a_oferta = "SetOfferBookCallbackV2"(Cb) -> i32;
    ao_teorico = "SetTheoreticalPriceCallback"(Cb) -> i32;
    ao_resultado = "SetTradingMessageResultCallback"(Cb) -> i32;
    ao_ordem = "SetOrderCallback"(Cb) -> i32;
    ao_posicao = "SetAssetPositionListCallback"(Cb) -> i32;
    ao_contrato = "SetAssetListInfoCallbackV2"(Cb) -> i32;
    traduzir = "TranslateTrade"(*const c_void, *mut NegocioDll) -> i32;
    nivel = "GetPriceGroup"(*const AtivoId, u8, i32, *mut Nivel) -> i32;
    niveis = "GetPriceDepthSideCount"(*const AtivoId, u8) -> i32;
    assinar = "SubscribeTicker"(W, W) -> i32;
    assinar_livro = "SubscribePriceDepth"(*const AtivoId) -> i32;
    assinar_ofertas = "SubscribeOfferBook"(W, W) -> i32;
    largar_ofertas = "UnsubscribeOfferBook"(W, W) -> i32;
    soltar = "FreePointer"(*const c_void, i32) -> i32;
    contrato = "RequestTickerInfo"(W, W) -> i32;
    n_contas = "GetAccountCount"() -> i32;
    contas = "GetAccounts"(i32, i32, i32, *mut ContaOut) -> i32;
    enviar = "SendOrder"(*const Envio) -> i64;
    cancelar = "SendCancelOrderV2"(*const Cancelamento) -> i32;
    alterar = "SendChangeOrderV2"(*const Alteracao) -> i32;
    ordem = "GetOrderDetails"(*mut OrdemOut) -> i32;
    ordens = "EnumerateAllOrders"(*const ContaId, u8, usize, Cb) -> i32;
    ordens_de = "EnumerateOrdersByInterval"(*const ContaId, u8, Data, Data, usize, Cb) -> i32;
    posicao = "GetPositionV2"(*mut PosicaoDll) -> i32;
}

pub const ESPERA: i64 = -2_147_483_644; // NL_WAITING_SERVER
const SEM_POSICAO: i64 = -2_147_483_637; // NL_NO_POSITION

// ------------------------------------------------------------------------------------------------ os avisos
/// O que a thread das ordens recebe da DLL (e das outras threads).
#[derive(Debug)]
pub enum Aviso {
    /// uma ordem mudou
    Ordem(i64),
    /// a corretora respondeu a um pedido: (ordem, codigo, texto)
    /// a ordem, a corretora, o codigo e o texto
    Resposta(i64, i32, u8, String),
    /// alguma posicao mudou (a DLL nao diz de qual ativo)
    Posicao,
    Contrato(Contrato),
    /// o motor pergunta por uma ordem dele que ficou calada
    Consultar(Ref),
    /// o envio levantou uma excecao: a ordem pode ter saido
    Perdida { r: Ref, ativo: Ativo, lado: Lado, qtd: i64 },
    /// um pedido do operador sobre uma ordem qualquer da conta
    Externo(Externo),
    /// o motor passou a outra conta, e estas sao as ordens que ela ja' tinha
    Conta((String, i32), Vec<Ficha>),
}

/// Tudo o que os avisos usam. Um so' por processo: a DLL nao deixa passar um ponteiro nosso.
struct Canal {
    f: Funcoes,
    entrada: Sender<Entrada>,
    avisos: Sender<Aviso>,
    assinados: OnceLock<[(Texto, AtivoId); N_ATIVOS]>,
    /// destes so' se grava o livro: nada deles chega a quem decide
    so_gravar: OnceLock<Vec<(Texto, AtivoId)>>,
    /// quem grava o livro ordem a ordem
    ofertas: OnceLock<Sender<Veio>>,
    /// de quais dos tres ele esta' assinado, e quantas das perdidas ja' se disseram no arquivo
    com_ofertas: [AtomicBool; N_ATIVOS],
    ditas: AtomicU64,
    /// a DLL ja' sabe quem ouve as ofertas
    ouve: AtomicBool,
}
// os ponteiros apontam para textos que vivem ate' o fim do processo
unsafe impl Send for Canal {}
unsafe impl Sync for Canal {}
static CANAL: OnceLock<Canal> = OnceLock::new();

/// Quantos livros se podem gravar: os tres do motor e os que so' se gravam.
pub const LIVROS: usize = 16;

/// O que se sabe da conexao, para quem vigia.
pub struct Conexao {
    /// quando a DLL falou pela ultima vez (qualquer aviso)
    pub ultimo: AtomicI64,
    /// login, roteamento, cotacao, ativacao: o ultimo estado de cada um (-1 = nada ainda)
    pub estados: [AtomicI32; 4],
    roteia: AtomicBool,
    /// quantas vezes uma corretora entrou: ela pode sair e voltar sem o servidor cair
    pub corretoras: AtomicU64,
    pub negocios: [AtomicU64; N_ATIVOS],
    pub livros: [AtomicU64; N_ATIVOS],
    /// o livro mudou desde a ultima gravacao
    pub livro_novo: [AtomicBool; LIVROS],
    pub nao_traduzidos: AtomicU64,
    pub edicoes: AtomicU64,
    /// o livro ordem a ordem: quantos avisos vieram de cada um, quantos esperam a gravacao, e os que nao couberam na fila
    pub ofertas: [AtomicU64; N_ATIVOS],
    pub ofertas_na_fila: AtomicI64,
    pub ofertas_perdidas: AtomicU64,
    /// e os que nao acharam quem os grave: a thread da gravacao parou
    pub ofertas_sem_quem: AtomicU64,
    /// as consultas do livro por preco em que a DLL falhou, e as que ela respondeu com um codigo negativo
    pub niveis_falharam: AtomicU64,
    pub niveis_negativos: AtomicU64,
    /// o que chegou de cada um
    pub chegada: [Chegada; N_ATIVOS],
    /// quanto os negocios do WIN levam ate' aqui
    pub entrega: Entrega,
}
pub static CONEXAO: Conexao = NADA_AINDA;
#[allow(clippy::declare_interior_mutable_const)]
const NADA_AINDA: Conexao = Conexao {
    ultimo: AtomicI64::new(0),
    estados: [const { AtomicI32::new(-1) }; 4],
    roteia: AtomicBool::new(false),
    corretoras: AtomicU64::new(0),
    negocios: [const { AtomicU64::new(0) }; N_ATIVOS],
    livros: [const { AtomicU64::new(0) }; N_ATIVOS],
    livro_novo: [const { AtomicBool::new(false) }; LIVROS],
    nao_traduzidos: AtomicU64::new(0),
    edicoes: AtomicU64::new(0),
    ofertas: [const { AtomicU64::new(0) }; N_ATIVOS],
    ofertas_na_fila: AtomicI64::new(0),
    ofertas_perdidas: AtomicU64::new(0),
    ofertas_sem_quem: AtomicU64::new(0),
    niveis_falharam: AtomicU64::new(0),
    niveis_negativos: AtomicU64::new(0),
    chegada: [const { Chegada::nova() }; N_ATIVOS],
    entrega: Entrega::nova(),
};
/// Quantos avisos das ofertas cabem na fila da gravacao (~120 MB): cheia, eles se perdem e se contam; a DLL nunca espera.
const CABEM: i64 = 2_000_000;

impl Conexao {
    /// A cotacao conectada e a ativacao valida: ja' se pode assinar.
    pub fn cotacao(&self) -> bool {
        matches!(self.estados[2].load(Relaxed), 4 | 5) && self.estados[3].load(Relaxed) == 0
    }
    pub fn roteamento(&self) -> i32 {
        self.estados[1].load(Relaxed)
    }
    /// O servidor de ordens aceitou a sessao. O aviso da DLL nao diz de qual corretora fala, e uma que nao e' a da conta pode
    /// estar fora (a do swing, de madrugada): so' a queda do servidor desfaz.
    pub fn roteia(&self) -> bool {
        self.roteia.load(Relaxed)
    }
    fn mudou(&self, tipo: i32, resultado: i32) {
        if let Some(e) = self.estados.get(tipo as usize) {
            e.store(resultado, Relaxed);
        }
        if (tipo, resultado) == (1, 5) {
            self.corretoras.fetch_add(1, Relaxed);
        }
        match (tipo, resultado) {
            (1, 2 | 5) => self.roteia.store(true, Relaxed), // o servidor, ou uma corretora por ele
            (1, 0 | 1) => self.roteia.store(false, Relaxed), // caiu, ou ainda esta' conectando
            _ => {}
        }
    }
}

/// O ticker da DLL e' este, inteiro? (outro contrato da mesma base nunca entra)
#[inline]
unsafe fn igual(t: W, nome: &Texto) -> bool {
    !t.is_null() && (0..nome.0.len()).all(|i| *t.add(i) == nome.0[i])
}

impl Canal {
    fn novo(f: Funcoes, entrada: Sender<Entrada>, avisos: Sender<Aviso>) -> Canal {
        Canal { f, entrada, avisos, assinados: OnceLock::new(), so_gravar: OnceLock::new(), ofertas: OnceLock::new(),
                com_ofertas: [const { AtomicBool::new(false) }; N_ATIVOS], ditas: AtomicU64::new(0), ouve: AtomicBool::new(false) }
    }
    /// Qual dos assinados e' este.
    #[inline]
    unsafe fn qual(&self, t: W) -> Option<Ativo> {
        let s = self.assinados.get()?;
        Ativo::TODOS.into_iter().find(|a| igual(t, &s[*a as usize].0))
    }
    /// A casa, na gravacao, de um que so' se grava.
    unsafe fn casa(&self, t: W) -> Option<usize> {
        self.so_gravar.get()?.iter().position(|x| igual(t, &x.0)).map(|k| N_ATIVOS + k)
    }

    /// Manda a' gravacao das ofertas, sem nunca esperar por ela.
    fn grava(&self, a: Ativo, v: Veio) {
        let Some(para) = self.ofertas.get() else { return };
        let c = &CONEXAO;
        c.ofertas[a as usize].fetch_add(1, Relaxed);
        if c.ofertas_na_fila.load(Relaxed) >= CABEM {
            c.ofertas_perdidas.fetch_add(1, Relaxed);
            return;
        }
        let manda = |v| {
            if para.send(v).is_ok() {
                c.ofertas_na_fila.fetch_add(1, Relaxed);
            } else {
                c.ofertas_sem_quem.fetch_add(1, Relaxed);
            }
        };
        let perdidas = c.ofertas_perdidas.load(Relaxed);
        let ditas = self.ditas.load(Relaxed);
        if perdidas != ditas {
            self.ditas.store(perdidas, Relaxed);
            manda(Veio::Uma(Oferta { chegou: agora(), numero: (perdidas - ditas) as i64, acao: PERDIDAS, ..Default::default() }));
        }
        manda(v);
    }
    /// Uma pagina do livro inteiro: copia, e devolve a memoria a' DLL com o tamanho que ela disse.
    unsafe fn pagina(&self, chegou: Ns, a: Option<Ativo>, lado: u8, p: *const c_void) {
        if p.is_null() {
            return;
        }
        let n = (p as *const i32).add(1).read_unaligned();
        if n < 12 {
            return;
        }
        if let Some(a) = a {
            let bytes = std::slice::from_raw_parts(p as *const u8, n as usize).to_vec();
            self.grava(a, Veio::Pagina { chegou, casa: a as u8, lado, bytes });
        }
        let _ = protegido(|| (self.f.soltar)(p, n) as i64);
    }
}

/// As letras de um texto da DLL, sem copiar: ate' o zero, e no maximo 24 (a hora tem 23).
unsafe fn letras(p: W) -> impl Iterator<Item = u16> + Clone {
    (0..if p.is_null() { 0 } else { 24 }).map_while(move |k| Some(*p.add(k)).filter(|x| *x != 0))
}

#[inline]
fn falou() -> Ns {
    let t = agora();
    CONEXAO.ultimo.store(t, Relaxed);
    t
}

impl Data {
    /// A hora da DLL e' a de Brasilia.
    #[inline]
    pub fn para_ms(&self) -> Ms {
        let d = dia_de_aaaammdd(self.ano as i64 * 10_000 + self.mes as i64 * 100 + self.dia as i64);
        d * 86_400_000 + ((self.hora as i64 * 60 + self.minuto as i64) * 60 + self.segundo as i64) * 1000 + self.ms as i64 + 3 * 3_600_000
    }
    pub fn de(ms: Ms) -> Data {
        let (dia, s) = (crate::relogio::dia_de(ms), crate::relogio::segundo_do_dia(ms));
        let d = crate::relogio::aaaammdd(dia);
        Data { ano: (d / 10_000) as u16, mes: (d / 100 % 100) as u16, semana: (dia + 4).rem_euclid(7) as u16, dia: (d % 100) as u16,
               hora: (s / 3600) as u16, minuto: (s / 60 % 60) as u16, segundo: (s % 60) as u16, ms: ms.rem_euclid(1000) as u16 }
    }
}

unsafe extern "system" fn cb_estado(tipo: i32, resultado: i32) {
    falou();
    CONEXAO.mudou(tipo, resultado);
}
unsafe extern "system" fn cb_progresso(_: AtivoRec, _: i32) {
    falou();
}
unsafe extern "system" fn cb_conta(_: i32, _: W, _: W, _: W) {
    falou();
}

unsafe extern "system" fn cb_negocio(a: AtivoId, p: *const c_void, marcas: u32) {
    let chegou = falou();
    let Some(c) = CANAL.get() else { return };
    let Some(ativo) = c.qual(a.ticker) else { return };
    let mut t = NegocioDll::default();
    if p.is_null() || protegido(|| (c.f.traduzir)(p, &mut t) as i64) != Ok(0) {
        CONEXAO.nao_traduzidos.fetch_add(1, Relaxed);
        return;
    }
    if marcas & 1 != 0 {
        CONEXAO.edicoes.fetch_add(1, Relaxed);
    }
    CONEXAO.negocios[ativo as usize].fetch_add(1, Relaxed);
    let ms = t.data.para_ms();
    if t.preco > 0.0 {
        let n = Negocio { ms, preco: t.preco, qtd: t.qtd, tipo: t.tipo as i32, comprador: t.comprador, vendedor: t.vendedor };
        let _ = c.entrada.send(Entrada::Evento(chegou, Evento::Negocio(ativo, n)));
        NO_AVISO.mais(agora() - chegou, chegou, 0);
    }
    CONEXAO.chegada[ativo as usize].negocio(chegou, chegou / 1_000_000 - ms);
    if ativo == Ativo::Win {
        CONEXAO.entrega.negocio(chegou, ms);
    }
}

/// O livro mudou. So' o topo vai para quem decide; a DLL manda um aviso por nivel e um no fim do lote (6): basta este.
unsafe extern "system" fn cb_livro(a: AtivoId, _lado: u8, _pos: i32, tipo: u8) {
    let chegou = falou();
    if tipo != 6 {
        return;
    }
    let Some(c) = CANAL.get() else { return };
    let Some(ativo) = c.qual(a.ticker) else {
        if let Some(k) = c.casa(a.ticker) {
            CONEXAO.livro_novo[k].store(true, Relaxed);
        }
        return;
    };
    CONEXAO.chegada[ativo as usize].falou(chegou);
    CONEXAO.livros[ativo as usize].fetch_add(1, Relaxed);
    CONEXAO.livro_novo[ativo as usize].store(true, Relaxed);
    let mut n = [Nivel::default(); 2];
    let id = &c.assinados.get().expect("qual() ja' leu")[ativo as usize].1;
    for lado in 0..2u8 {
        if protegido(|| (c.f.nivel)(id, lado, 0, &mut n[lado as usize]) as i64) != Ok(0) {
            return;
        }
    }
    // no leilao o topo e' teorico e cruzado: nao e' preco de sair
    if (n[0].marcas | n[1].marcas) & 1 == 0 {
        let _ = c.entrada.send(Entrada::Evento(chegou, Evento::Topo(ativo, n[0].preco, n[1].preco)));
    }
    NO_AVISO.mais(agora() - chegou, chegou, 1);
}

/// Uma mudanca do livro ordem a ordem.
#[allow(clippy::too_many_arguments)]
unsafe extern "system" fn cb_oferta(a: AtivoRec, acao: i32, posicao: i32, lado: i32, qtd: i32, corretora: i32, numero: i64, preco: f64,
                                    com_preco: i32, com_qtd: i32, com_hora: i32, com_numero: i32, com_corretora: i32, hora: W,
                                    venda: *const c_void, compra: *const c_void) {
    let chegou = falou();
    let Some(c) = CANAL.get() else { return };
    let ativo = c.qual(a.ticker);
    CONEXAO.entrega.oferta(chegou);
    if let Some(a) = ativo {
        CONEXAO.chegada[a as usize].falou(chegou);
    }
    if acao == INTEIRO as i32 {
        c.pagina(chegou, ativo, 1, venda);
        c.pagina(chegou, ativo, 0, compra);
        return;
    }
    let Some(ativo) = ativo else { return };
    let (hora, estranha) = hora_e_marca(letras(hora));
    let marcas = [com_preco, com_qtd, com_hora, com_numero, com_corretora].iter().enumerate().fold(estranha, |m, (k, x)| m | (((*x != 0) as u8) << k));
    c.grava(ativo, Veio::Uma(Oferta { chegou, hora, numero, preco, qtd, corretora, posicao, acao: acao as u8, lado: lado as u8, marcas, casa: ativo as u8 }));
    NO_AVISO.mais(agora() - chegou, chegou, 3);
}
/// O preco e a quantidade em que o leilao fecharia agora.
unsafe extern "system" fn cb_teorico(a: AtivoRec, preco: f64, qtd: i64) {
    let chegou = falou();
    let Some(c) = CANAL.get() else { return };
    if let Some(a) = c.qual(a.ticker).filter(|_| c.com_ofertas.iter().any(|x| x.load(Relaxed))) {
        c.grava(a, Veio::Uma(Oferta { chegou, preco, numero: qtd, acao: TEORICO, casa: a as u8, ..Default::default() }));
    }
}

unsafe extern "system" fn cb_estado_do_ativo(a: AtivoRec, _data: W, estado: i32) {
    let chegou = falou();
    let Some(c) = CANAL.get() else { return };
    if let Some(ativo) = c.qual(a.ticker) {
        ESTADO_DO_ATIVO[ativo as usize].store(estado, Relaxed);
        // congelado, inibido, leilao, fechado, pre-abertura: nada abre
        let _ = c.entrada.send(Entrada::Evento(chegou, Evento::Leilao(ativo, matches!(estado, 2 | 3 | 4 | 6 | 13))));
    }
}
pub static ESTADO_DO_ATIVO: [AtomicI32; N_ATIVOS] = [const { AtomicI32::new(-1) }; N_ATIVOS];

unsafe extern "system" fn cb_ordem(o: OrdemId) {
    falou();
    if let Some(c) = CANAL.get() {
        let _ = c.avisos.send(Aviso::Ordem(o.local));
    }
}
unsafe extern "system" fn cb_resultado(r: *const Resultado) {
    falou();
    if let (Some(c), Some(r)) = (CANAL.get(), r.as_ref()) {
        let _ = c.avisos.send(Aviso::Resposta(r.ordem.local, r.corretora, r.codigo, ler(r.texto)));
    }
}
unsafe extern "system" fn cb_posicao(_: ContaId, _: AtivoId, _: i64) {
    falou();
    if let Some(c) = CANAL.get() {
        let _ = c.avisos.send(Aviso::Posicao);
    }
}
#[allow(clippy::too_many_arguments)]
unsafe extern "system" fn cb_contrato(a: AtivoRec, _n: W, _d: W, _mn: i64, _mx: i64, _lote: i64, _t: i32, _s: i32, tick: f64, mult: f64,
                                      validade: W, _i: W, _s1: W, _s2: W, _s3: W) {
    falou();
    if let Some(c) = CANAL.get() {
        // "DD/MM/AAAA HH:MM:SS"
        let v = ler(validade);
        let n = |i: usize, j: usize| v.get(i..j).and_then(|x| x.parse::<i64>().ok()).unwrap_or(0);
        let vence = n(6, 10) * 10_000 + n(3, 5) * 100 + n(0, 2);
        let _ = c.avisos.send(Aviso::Contrato(Contrato { ticker: ler(a.ticker), vence, tick, multiplicador: mult }));
    }
}

unsafe extern "system" fn uma_ordem(o: *const OrdemDll, saida: *mut c_void) -> i32 {
    if let Some(o) = o.as_ref() {
        (*(saida as *mut Vec<Ficha>)).push(Ficha {
            local: o.id.local, nome: ler(o.id.da_bolsa), conta: (ler(o.conta.conta), o.conta.corretora), ativo: None,
            ticker: ler(o.ativo.ticker), lado: if o.lado == 1 { 1 } else { -1 }, tipo: o.tipo, qtd: o.qtd, executada: o.executada,
            medio: o.medio, preco: o.preco, disparo: o.disparo, estado: o.estado, mudou: o.datas[1], texto: ler(o.texto),
        });
    }
    1
}

// ------------------------------------------------------------------------------------------------ o uso
/// A DLL carregada. As chamadas daqui podem demorar: nunca de dentro de um aviso.
#[derive(Clone, Copy)]
pub struct Dll {
    f: Funcoes,
}

/// O codigo que uma chamada devolveu, ou a excecao dela.
fn codigo(r: Result<i64, u32>) -> Result<(), String> {
    match r {
        Ok(0) => Ok(()),
        Ok(x) => Err(format!("codigo {x}")),
        Err(e) => Err(format!("excecao {e:#x}")),
    }
}

impl Dll {
    /// Carrega e prende os canais. Uma vez por processo.
    pub fn carregar(caminho: &str, entrada: Sender<Entrada>, avisos: Sender<Aviso>) -> Result<Dll, String> {
        let f = unsafe {
            let h = LoadLibraryW(Texto::novo(caminho).p());
            if h.is_null() {
                return Err(format!("a ProfitDLL nao carregou de {caminho} (erro {} do Windows)", GetLastError()));
            }
            Funcoes::achar(h)?
        };
        CANAL.set(Canal::novo(f, entrada, avisos)).map_err(|_| "a DLL ja' foi carregada".to_string())?;
        Ok(Dll { f })
    }

    pub fn entrar(&self, chave: &str, usuario: &str, senha: &str) -> Result<(), String> {
        let (k, u, s, nada) = (Texto::novo(chave), Texto::novo(usuario), Texto::novo(senha), std::ptr::null());
        let f = self.f;
        codigo(protegido(|| unsafe {
            (f.login)(k.p(), u.p(), s.p(), cb_estado as Cb, nada, nada, cb_conta as Cb, nada, nada, nada, nada, nada, cb_progresso as Cb, nada) as i64
        }))?;
        // a DLL pode guardar os ponteiros do login: estes textos ficam ate' o fim
        std::mem::forget((k, u, s));
        let ligar = |nome: &str, r: Result<i64, u32>| codigo(r).map_err(|e| format!("{nome}: {e}"));
        unsafe {
            ligar("historico de ordens", protegido(|| (f.historico_de_ordens)(1) as i64))?;
            ligar("aviso de resultado", protegido(|| (f.ao_resultado)(cb_resultado as Cb) as i64))?;
            ligar("aviso de ordem", protegido(|| (f.ao_ordem)(cb_ordem as Cb) as i64))?;
            ligar("aviso de posicao", protegido(|| (f.ao_posicao)(cb_posicao as Cb) as i64))?;
            ligar("aviso de contrato", protegido(|| (f.ao_contrato)(cb_contrato as Cb) as i64))?;
            ligar("aviso de estado do ativo", protegido(|| (f.ao_estado)(cb_estado_do_ativo as Cb) as i64))?;
            ligar("aviso do livro", protegido(|| (f.ao_livro)(cb_livro as Cb) as i64))?;
            ligar("aviso de negocio", protegido(|| (f.ao_negocio)(cb_negocio as Cb) as i64))
        }
    }

    pub fn sair(&self) {
        let f = self.f;
        let _ = protegido(|| unsafe { (f.fim)() as i64 });
    }

    /// Pergunta por um contrato; a resposta vem em `Aviso::Contrato`.
    pub fn pedir_contrato(&self, ticker: &str) -> Result<(), String> {
        let (t, b, f) = (Texto::novo(ticker), Texto::novo("F"), self.f);
        codigo(protegido(|| unsafe { (f.contrato)(t.p(), b.p()) as i64 }))
    }

    /// Diz quais sao os tres contratos, e de quais outros so' se grava o livro. Uma vez por processo; a posicao e as ordens ja' se
    /// podem ler.
    pub fn fixar(&self, tickers: &[String; N_ATIVOS], so_gravar: &[String]) -> Result<(), String> {
        let bolsa = Box::leak(Box::new(Texto::novo("F")));
        let monta = |t: &String| {
            let nome = Texto::novo(t);
            let p = nome.p(); // o Vec nao se move ao mudar de dono: o ponteiro vale
            (nome, AtivoId { versao: 0, ticker: p, bolsa: bolsa.p(), feed: 0 })
        };
        let c = CANAL.get().ok_or("a DLL nao foi carregada")?;
        let _ = c.so_gravar.set(so_gravar.iter().take(LIVROS - N_ATIVOS).map(monta).collect());
        c.assinados.set([monta(&tickers[0]), monta(&tickers[1]), monta(&tickers[2])]).map_err(|_| "os contratos ja' foram fixados".into())
    }

    /// Assina os negocios e o livro dos tres, e so' o livro dos que so' se gravam. Devolve quais destes a DLL recusou, com o codigo:
    /// nenhum deles segura a subida.
    pub fn assinar(&self) -> Result<Vec<String>, String> {
        let (f, c) = (self.f, CANAL.get().ok_or("a DLL nao foi carregada")?);
        let quem = |nome: &Texto, e| format!("{}: {e}", String::from_utf16_lossy(&nome.0[..nome.0.len() - 1]));
        let livro = |id: &AtivoId| codigo(protegido(|| unsafe { (f.assinar_livro)(id) as i64 }));
        for (nome, id) in c.assinados.get().ok_or("os contratos nao foram fixados")? {
            codigo(protegido(|| unsafe { (f.assinar)(id.ticker, id.bolsa) as i64 }))
                .and_then(|_| livro(id))
                .map_err(|e| format!("assinar {}", quem(nome, e)))?;
        }
        Ok(c.so_gravar.get().into_iter().flatten().filter_map(|(nome, id)| livro(id).err().map(|e| quem(nome, e))).collect())
    }

    /// Para onde vai o livro ordem a ordem. Uma vez por processo.
    pub fn gravar_ofertas(&self, para: Sender<Veio>) {
        if let Some(c) = CANAL.get() {
            let _ = c.ofertas.set(para);
        }
    }

    /// Assina o livro ordem a ordem dos `quantos` primeiros (1 o WIN, 2 o WIN e o WDO) e larga o dos outros. So' pede o que muda.
    pub fn ofertas(&self, quantos: usize) -> Result<(), String> {
        let (f, c) = (self.f, CANAL.get().ok_or("a DLL nao foi carregada")?);
        if quantos > 0 && !c.ouve.swap(true, Relaxed) {
            codigo(protegido(|| unsafe { (f.a_oferta)(cb_oferta as Cb) as i64 })).map_err(|e| format!("aviso das ofertas: {e}"))?;
            codigo(protegido(|| unsafe { (f.ao_teorico)(cb_teorico as Cb) as i64 })).map_err(|e| format!("aviso do preco teorico: {e}"))?;
        }
        for (k, (_, id)) in c.assinados.get().ok_or("os contratos nao foram fixados")?.iter().enumerate() {
            let quer = k < quantos;
            if quer != c.com_ofertas[k].load(Relaxed) {
                let pede = if quer { f.assinar_ofertas } else { f.largar_ofertas };
                codigo(protegido(|| unsafe { pede(id.ticker, id.bolsa) as i64 })).map_err(|e| format!("{}: {e}", Ativo::TODOS[k].nome()))?;
                c.com_ofertas[k].store(quer, Relaxed);
            }
        }
        Ok(())
    }

    /// Larga o livro ordem a ordem deste e o assina de novo: a cada assinatura o servidor manda o livro inteiro. O que falhar no meio, a
    /// tentativa seguinte continua dali.
    pub fn renovar_ofertas(&self, a: Ativo) -> Result<(), String> {
        let (f, c, id) = (self.f, CANAL.get().ok_or("a DLL nao foi carregada")?, Dll::id(a));
        let assinado = &c.com_ofertas[a as usize];
        if assinado.load(Relaxed) {
            codigo(protegido(|| unsafe { (f.largar_ofertas)(id.ticker, id.bolsa) as i64 }))?;
            assinado.store(false, Relaxed);
        }
        codigo(protegido(|| unsafe { (f.assinar_ofertas)(id.ticker, id.bolsa) as i64 }))?;
        assinado.store(true, Relaxed);
        Ok(())
    }

    fn id(a: Ativo) -> AtivoId {
        CANAL.get().and_then(|c| c.assinados.get()).expect("os contratos sao assinados na subida")[a as usize].1
    }

    /// (conta, corretora) de cada conta que o usuario tem.
    pub fn contas(&self) -> Vec<(String, i32)> {
        let f = self.f;
        let n = protegido(|| unsafe { (f.n_contas)() as i64 }).unwrap_or(0).clamp(0, 64) as usize;
        let mut b: Vec<ContaOut> = vec![unsafe { std::mem::zeroed() }; n];
        let p = b.as_mut_ptr();
        let veio = protegido(|| unsafe { (f.contas)(0, 0, n as i32, p) as i64 }).unwrap_or(0).clamp(0, n as i64) as usize;
        b[..veio].iter().map(|c| (String::from_utf16_lossy(&c.conta[..c.n_conta.clamp(0, 100) as usize]), c.corretora)).collect()
    }

    /// `n` niveis de um lado (0 compra, 1 venda) do livro desta casa em `out`; devolve quantos vieram. `None` = um nivel falhou: o
    /// livro mudou no meio da leitura e o que veio nao e' um retrato.
    pub fn livro(&self, casa: usize, lado: u8, out: &mut [Nivel]) -> Option<usize> {
        let c = CANAL.get()?;
        let (f, id) = (self.f, match casa.checked_sub(N_ATIVOS) {
            None => c.assinados.get()?[casa].1,
            Some(k) => c.so_gravar.get()?.get(k)?.1,
        });
        let total = quantos(protegido(|| unsafe { (f.niveis)(&id, lado) as i64 }), &CONEXAO.niveis_falharam, &CONEXAO.niveis_negativos)?;
        let n = total.min(out.len());
        for (k, x) in out[..n].iter_mut().enumerate() {
            *x = Nivel::default();
            if protegido(|| unsafe { (f.nivel)(&id, lado, k as i32, x) as i64 }) != Ok(0) {
                return None;
            }
        }
        Some(n)
    }
}

/// Quantos niveis a DLL diz ter. Uma excecao nao e' um lado vazio: nao se leu. O codigo negativo conta como vazio, como sempre: nao se sabe
/// se ela o usa para isso.
fn quantos(r: Result<i64, u32>, falhas: &AtomicU64, negativos: &AtomicU64) -> Option<usize> {
    match r {
        Ok(n) if n >= 0 => Some(n as usize),
        Ok(_) => {
            negativos.fetch_add(1, Relaxed);
            Some(0)
        }
        Err(_) => {
            falhas.fetch_add(1, Relaxed);
            None
        }
    }
}

struct Eu {
    conta: Texto,
    corretora: i32,
    senha: Texto,
}
// os ponteiros sao de textos que ela mesma guarda, e ninguem os muda
unsafe impl Send for Eu {}
unsafe impl Sync for Eu {}
impl Eu {
    fn id(&self) -> ContaId {
        ContaId { versao: 0, corretora: self.corretora, conta: self.conta.p(), sub: std::ptr::null(), reservado: 0 }
    }
}

/// Uma conta aberta para operar: a DLL mais quem somos. As copias dividem a conta: `trocar` numa troca em todas, e espera a
/// chamada que estiver no meio.
#[derive(Clone)]
pub struct Mao {
    dll: Dll,
    eu: Arc<RwLock<Eu>>,
}

impl Mao {
    pub fn nova(dll: Dll, conta: &str, corretora: i32, senha: &str) -> Mao {
        Mao { dll, eu: Arc::new(RwLock::new(Eu { conta: Texto::novo(conta), corretora, senha: Texto::novo(senha) })) }
    }
    fn eu(&self) -> RwLockReadGuard<'_, Eu> {
        self.eu.read().unwrap_or_else(|e| e.into_inner())
    }
    pub fn dll(&self) -> Dll {
        self.dll
    }
    pub fn trocar(&self, conta: &str, corretora: i32) {
        let mut eu = self.eu.write().unwrap_or_else(|e| e.into_inner());
        (eu.conta, eu.corretora) = (Texto::novo(conta), corretora);
    }

    /// Manda uma ordem. `Ok(id)`; `Err(Some(codigo))` = a DLL recusou, nada saiu; `Err(None)` = uma excecao: pode ter saido.
    pub fn enviar(&self, a: Ativo, lado: Lado, qtd: i64, tipo: Tipo) -> Result<i64, Option<i64>> {
        let (tipo, preco, disparo) = match tipo {
            Tipo::Mercado => (1, -1.0, -1.0),
            Tipo::Limite(p) => (2, p, -1.0),
            Tipo::Stop { disparo, limite } => (4, limite, disparo),
        };
        let eu = self.eu();
        let o = Envio {
            versao: 2, conta: eu.id(), ativo: Dll::id(a), senha: eu.senha.p(), tipo,
            lado: if lado == Lado::Compra { 1 } else { 2 }, preco, disparo, qtd, mensagem: -1,
        };
        let f = self.dll.f;
        match protegido(|| unsafe { (f.enviar)(&o) }) {
            Ok(id) if id >= 0 => Ok(id),
            Ok(e) => Err(Some(e)),
            Err(_) => Err(None),
        }
    }

    pub fn cancelar(&self, local: i64) -> Result<(), String> {
        let eu = self.eu();
        let c = Cancelamento { versao: 0, conta: eu.id(), ordem: OrdemId { versao: 0, local, da_bolsa: std::ptr::null() },
                               senha: eu.senha.p() };
        let f = self.dll.f;
        codigo(protegido(|| unsafe { (f.cancelar)(&c) as i64 }))
    }

    /// `disparo` = 0 numa limite.
    pub fn alterar(&self, local: i64, qtd: i64, preco: f64, disparo: f64) -> Result<(), String> {
        let eu = self.eu();
        let x = Alteracao { versao: 0, conta: eu.id(), ordem: OrdemId { versao: 0, local, da_bolsa: std::ptr::null() },
                            senha: eu.senha.p(), preco, disparo: if disparo > 0.0 { disparo } else { -1.0 }, qtd };
        let f = self.dll.f;
        codigo(protegido(|| unsafe { (f.alterar)(&x) as i64 }))
    }

    /// O que a DLL sabe de uma ordem agora (leitura local).
    pub fn ordem(&self, local: i64) -> Option<Ficha> {
        let mut o: OrdemOut = unsafe { std::mem::zeroed() };
        o.id.local = local;
        let f = self.dll.f;
        if protegido(|| unsafe { (f.ordem)(&mut o) as i64 }) != Ok(0) {
            return None;
        }
        // a 1a chamada diz os tamanhos; a 2a preenche os textos
        let cabe = |n: i32| vec![0u16; n.clamp(0, 4096) as usize + 2];
        let (mut t, mut b, mut m) = (cabe(o.ativo.n_ticker), cabe(o.ativo.n_bolsa), cabe(o.n_texto));
        (o.ativo.ticker, o.ativo.bolsa, o.texto) = (t.as_mut_ptr(), b.as_mut_ptr(), m.as_mut_ptr());
        let textos = o.n_texto <= 4096 && protegido(|| unsafe { (f.ordem)(&mut o) as i64 }) == Ok(0);
        let le = |v: &[u16]| String::from_utf16_lossy(&v[..v.iter().position(|x| *x == 0).unwrap_or(v.len())]);
        let ticker = if textos { le(&t) } else { String::new() };
        Some(Ficha {
            local, nome: String::new(), conta: (le(&o.conta.conta), o.conta.corretora), ativo: assinado(&ticker), ticker,
            lado: if o.lado == 1 { 1 } else { -1 }, tipo: o.tipo, qtd: o.qtd, executada: o.executada, medio: o.medio, preco: o.preco,
            disparo: o.disparo, estado: o.estado, mudou: o.datas[1], texto: if textos { le(&m) } else { String::new() },
        })
    }

    /// As ordens da conta que a DLL ja' tem (leitura local).
    pub fn ordens(&self) -> Vec<Ficha> {
        let mut v: Vec<Ficha> = Vec::new();
        let eu = self.eu();
        let (q, f, p) = (eu.id(), self.dll.f, &mut v as *mut Vec<Ficha> as usize);
        let _ = protegido(|| unsafe { (f.ordens)(&q, 0, p, uma_ordem as Cb) as i64 });
        self.com_o_ativo(v)
    }

    /// As ordens de `de` ate' `ate`, pedidas ao servidor. `Err(ESPERA)` = ainda nao chegou: chamar de novo.
    pub fn ordens_de(&self, de: Ms, ate: Ms) -> Result<Vec<Ficha>, i64> {
        let mut v: Vec<Ficha> = Vec::new();
        let eu = self.eu();
        let (q, f, p) = (eu.id(), self.dll.f, &mut v as *mut Vec<Ficha> as usize);
        let (a, b) = (Data::de(de), Data::de(ate));
        match protegido(|| unsafe { (f.ordens_de)(&q, 0, a, b, p, uma_ordem as Cb) as i64 }) {
            Ok(0) => Ok(self.com_o_ativo(v)),
            Ok(e) => Err(e),
            Err(e) => Err(-(e as i64)),
        }
    }

    fn com_o_ativo(&self, mut v: Vec<Ficha>) -> Vec<Ficha> {
        for o in v.iter_mut() {
            o.ativo = assinado(&o.ticker);
        }
        v
    }

    fn visao(&self, a: Ativo, tipo: u8) -> Result<NaConta, String> {
        let mut p: PosicaoDll = unsafe { std::mem::zeroed() };
        let eu = self.eu();
        (p.versao, p.conta, p.ativo, p.tipo) = (1, eu.id(), Dll::id(a), tipo);
        let f = self.dll.f;
        let r = protegido(|| unsafe { (f.posicao)(&mut p) as i64 });
        if r == Ok(SEM_POSICAO) {
            return Ok(NaConta::default());
        }
        codigo(r)?;
        let s = if p.lado == 2 { -1 } else { 1 };
        Ok(NaConta { posicao: s * p.aberta.abs(), medio: p.medio, compras: (p.comprado, p.medio_compra), vendas: (p.vendido, p.medio_venda) })
    }

    /// A posicao do ativo e o que se comprou e vendeu hoje. A DLL tem duas visoes da conta: a posicao vem da consolidada (2), a
    /// unica que mostra o que ficou de ontem; o giro do dia vem da day trade (1), a que o Profit mostra.
    pub fn posicao(&self, a: Ativo) -> Result<NaConta, String> {
        let p = self.visao(a, 2)?;
        Ok(match self.visao(a, 1) {
            Ok(d) => NaConta { compras: d.compras, vendas: d.vendas, ..p },
            Err(_) => p,
        })
    }
}

pub enum Tipo {
    Mercado,
    Limite(f64),
    Stop { disparo: f64, limite: f64 },
}

fn assinado(ticker: &str) -> Option<Ativo> {
    let t = Texto::novo(ticker);
    unsafe { CANAL.get()?.qual(t.p()) }
}

#[cfg(test)]
mod testes {
    use super::*;
    use std::mem::{offset_of, size_of};
    use std::sync::mpsc::channel;
    use std::sync::Mutex;

    #[test]
    fn a_corretora_que_nao_e_a_da_conta_nao_derruba_o_roteamento() {
        #[allow(clippy::borrow_interior_mutable_const)]
        let c = NADA_AINDA;
        assert!(!c.roteia());
        c.mudou(1, 1);
        assert!(!c.roteia());
        // simulador e day trade no ar, a do swing fora, nesta ordem
        for e in [2, 5, 5, 3] {
            c.mudou(1, e);
        }
        assert!(c.roteia());
        c.mudou(1, 4);
        assert!(c.roteia());
        c.mudou(1, 0);
        assert!(!c.roteia(), "o servidor caiu");
        c.mudou(1, 5);
        assert!(c.roteia());
    }

    #[test]
    fn a_corretora_que_sai_e_volta_conta_mesmo_com_o_servidor_no_ar() {
        #[allow(clippy::borrow_interior_mutable_const)]
        let c = NADA_AINDA;
        for e in [1, 2, 5, 4] {
            c.mudou(1, e);
        }
        assert_eq!((c.roteia(), c.corretoras.load(Relaxed)), (true, 1));
        c.mudou(1, 5);
        assert_eq!((c.roteia(), c.corretoras.load(Relaxed)), (true, 2), "ela voltou: o que recusou vai de novo");
        c.mudou(2, 5);
        assert_eq!(c.corretoras.load(Relaxed), 2, "a cotacao nao conta");
    }

    #[test]
    fn os_campos_estao_onde_a_dll_espera() {
        // os tamanhos e posicoes medidos com a propria DLL
        assert_eq!((size_of::<AtivoRec>(), size_of::<AtivoId>(), size_of::<Nivel>(), size_of::<NegocioDll>()), (20, 32, 40, 64));
        assert_eq!((offset_of!(NegocioDll, numero), offset_of!(NegocioDll, preco), offset_of!(NegocioDll, comprador), offset_of!(NegocioDll, tipo)), (20, 24, 48, 56));
        assert_eq!((offset_of!(Nivel, preco), offset_of!(Nivel, ofertas), offset_of!(Nivel, qtd), offset_of!(Nivel, marcas)), (8, 16, 24, 32));
        assert_eq!((size_of::<ContaId>(), size_of::<ContaOut>(), size_of::<OrdemId>(), size_of::<AtivoIdOut>()), (32, 424, 24, 40));
        assert_eq!((offset_of!(ContaOut, n_conta), offset_of!(ContaOut, sub), offset_of!(ContaOut, reservado)), (208, 212, 416));
        assert_eq!((size_of::<Envio>(), offset_of!(Envio, ativo), offset_of!(Envio, senha), offset_of!(Envio, tipo), offset_of!(Envio, lado)), (120, 40, 72, 80, 81));
        assert_eq!((offset_of!(Envio, preco), offset_of!(Envio, disparo), offset_of!(Envio, qtd), offset_of!(Envio, mensagem)), (88, 96, 104, 112));
        assert_eq!((size_of::<Cancelamento>(), offset_of!(Cancelamento, ordem), offset_of!(Cancelamento, senha)), (72, 40, 64));
        assert_eq!((size_of::<Alteracao>(), offset_of!(Alteracao, preco), offset_of!(Alteracao, disparo), offset_of!(Alteracao, qtd)), (96, 72, 80, 88));
        assert_eq!((size_of::<PosicaoDll>(), offset_of!(PosicaoDll, aberta), offset_of!(PosicaoDll, lado), offset_of!(PosicaoDll, medio_venda)), (216, 72, 88, 96));
        assert_eq!((offset_of!(PosicaoDll, medio_compra), offset_of!(PosicaoDll, tipo), offset_of!(PosicaoDll, evento)), (112, 200, 208));
        assert_eq!((size_of::<Resultado>(), offset_of!(Resultado, mensagem), offset_of!(Resultado, codigo), offset_of!(Resultado, texto)), (64, 32, 40, 48));
        assert_eq!((size_of::<OrdemDll>(), offset_of!(OrdemDll, qtd), offset_of!(OrdemDll, lado), offset_of!(OrdemDll, datas), offset_of!(OrdemDll, texto)), (232, 96, 144, 148, 216));
        assert_eq!((size_of::<OrdemOut>(), offset_of!(OrdemOut, ativo), offset_of!(OrdemOut, qtd), offset_of!(OrdemOut, medio), offset_of!(OrdemOut, estado)), (640, 456, 496, 536, 546));
        assert_eq!((offset_of!(OrdemOut, datas), offset_of!(OrdemOut, texto), offset_of!(OrdemOut, n_texto), offset_of!(OrdemOut, evento)), (548, 616, 624, 632));
    }

    /// Os pedidos que a DLL de mentira ouviu, e os ponteiros que ela recebeu de volta.
    static PEDIDOS: Mutex<Vec<String>> = Mutex::new(vec![]);
    unsafe extern "system-unwind" fn assina(t: W, b: W) -> i32 {
        PEDIDOS.lock().unwrap().push(format!("+{}.{}", ler(t), ler(b)));
        0
    }
    unsafe extern "system-unwind" fn larga(t: W, _: W) -> i32 {
        PEDIDOS.lock().unwrap().push(format!("-{}", ler(t)));
        0
    }
    unsafe extern "system-unwind" fn solta(p: *const c_void, n: i32) -> i32 {
        PEDIDOS.lock().unwrap().push(format!("solta {:x} {n}", p as usize));
        0
    }
    unsafe extern "system-unwind" fn avisa(_: Cb) -> i32 {
        PEDIDOS.lock().unwrap().push("avisa".into());
        0
    }

    /// O unico teste que poe um canal no lugar (ele e' do processo inteiro).
    #[test]
    fn o_livro_ordem_a_ordem_vai_so_a_gravacao() {
        use crate::ofertas::{COM_CORRETORA, COM_HORA, COM_NUMERO, COM_PRECO, COM_QTD, PERDIDAS, TEORICO};
        let pediu = || std::mem::take(&mut *PEDIDOS.lock().unwrap());
        let f = Funcoes { assinar_ofertas: assina, largar_ofertas: larga, soltar: solta, a_oferta: avisa, ao_teorico: avisa, ..Funcoes::nenhuma() };
        let ((entrada, decide), (avisos, _ordens)) = (channel(), channel());
        assert!(CANAL.set(Canal::novo(f, entrada, avisos)).is_ok());
        let dll = Dll { f };
        dll.fixar(&["WING27", "WDOF27", "BITF27"].map(String::from), &["INDG27".into()]).unwrap();
        dll.assinar().unwrap();
        assert!(pediu().is_empty(), "sem a chave, a DLL nem sabe que ele existe");

        let (b, h) = (Texto::novo("F"), Texto::novo("16/12/2026 08:58:00.100"));
        let de = |t: &Texto| AtivoRec { ticker: t.p(), bolsa: b.p(), feed: 0 };
        let [win, wdo, ind] = ["WING27", "WDOF27", "INDG27"].map(Texto::novo);
        let nada = std::ptr::null();
        let entra = |t: &Texto| unsafe { cb_oferta(de(t), 0, 302, 1, 10, 114, 7_000_000_000_001, 167_680.0, 1, 1, 1, 1, 1, h.p(), nada, nada) };
        entra(&win); // antes de haver quem grave: nada acontece
        let (para, grava) = channel();
        dll.gravar_ofertas(para);

        // a chave: so' se pede o que muda
        for (n, pede) in [(0, vec![]), (1, vec!["avisa", "avisa", "+WING27.F"]), (1, vec![]), (2, vec!["+WDOF27.F"]), (0, vec!["-WING27", "-WDOF27"]),
                          (2, vec!["+WING27.F", "+WDOF27.F"])] {
            dll.ofertas(n).unwrap();
            assert_eq!(pediu(), pede, "com {n}");
        }
        // o livro inteiro de novo, so' deste; e o ajuste segue valendo
        dll.renovar_ofertas(Ativo::Win).unwrap();
        assert_eq!(pediu(), ["-WING27", "+WING27.F"]);
        dll.renovar_ofertas(Ativo::Wdo).unwrap();
        assert_eq!(pediu(), ["-WDOF27", "+WDOF27.F"]);
        dll.ofertas(2).unwrap();
        assert!(pediu().is_empty(), "os dois seguem assinados");

        // cada campo no lugar dele
        let antes = agora();
        entra(&win);
        let com = COM_PRECO | COM_QTD | COM_HORA | COM_NUMERO;
        let Ok(Veio::Uma(o)) = grava.try_recv() else { panic!("a oferta nao chegou") };
        assert!((antes..=agora()).contains(&o.chegou));
        assert_eq!(o, Oferta { chegou: o.chegou, hora: 1_797_411_480_100, numero: 7_000_000_000_001, preco: 167_680.0, qtd: 10, corretora: 114,
                               posicao: 302, acao: 0, lado: 1, marcas: com | COM_CORRETORA, casa: 0 });
        let v = Texto::novo("01/01/1990 00:00:00.000");
        unsafe { cb_oferta(de(&wdo), 2, 167, 0, -813, 0, 0, 0.0, 1, 1, 1, 1, 0, v.p(), nada, nada) };
        let Ok(Veio::Uma(o)) = grava.try_recv() else { panic!() };
        assert_eq!((o.casa, o.acao, o.lado, o.qtd, o.hora, o.marcas, o.posicao), (1, 2, 0, -813, 631_152_000_000, com, 167));
        entra(&ind);
        assert!(grava.try_recv().is_err(), "de outro contrato, nada");

        // o livro inteiro: a venda e a compra, copiadas e devolvidas a' DLL com o tamanho que ela disse
        let folha = |q: i32, n: usize| {
            let mut x = vec![7u8; n];
            x[..4].copy_from_slice(&q.to_le_bytes());
            x[4..8].copy_from_slice(&(n as i32).to_le_bytes());
            x
        };
        let (vende, compra, torta) = (folha(1, 65), folha(0, 12), folha(1, 11));
        let ponte = |x: &Vec<u8>| x.as_ptr() as *const c_void;
        unsafe { cb_oferta(de(&win), 4, 0, 0, 0, 0, 0, 0.0, 0, 0, 0, 0, 0, nada as W, ponte(&vende), ponte(&compra)) };
        for (lado, x) in [(1u8, &vende), (0, &compra)] {
            let Ok(Veio::Pagina { casa: 0, lado: l, bytes, .. }) = grava.try_recv() else { panic!("a pagina nao chegou") };
            assert_eq!((l, &bytes), (lado, x));
        }
        assert_eq!(pediu(), [format!("solta {:x} 65", vende.as_ptr() as usize), format!("solta {:x} 12", compra.as_ptr() as usize)]);
        // sem ponteiro, ou com um tamanho que nao pode ser: nem se le nem se devolve
        unsafe { cb_oferta(de(&win), 4, 0, 0, 0, 0, 0, 0.0, 0, 0, 0, 0, 0, nada as W, nada, ponte(&torta)) };
        assert!(grava.try_recv().is_err() && pediu().is_empty());

        // o preco teorico
        unsafe { cb_teorico(de(&win), 167_065.0, 75_880) };
        let Ok(Veio::Uma(o)) = grava.try_recv() else { panic!() };
        assert_eq!((o.acao, o.preco, o.numero, o.casa), (TEORICO, 167_065.0, 75_880, 0));

        // a fila cheia: conta o que se perdeu, sem esperar, e diz quantos no proximo que couber
        let vieram = CONEXAO.ofertas[0].load(Relaxed);
        let tinha = CONEXAO.ofertas_na_fila.swap(CABEM, Relaxed);
        for _ in 0..3 {
            entra(&win);
        }
        assert!(grava.try_recv().is_err());
        CONEXAO.ofertas_na_fila.store(tinha, Relaxed);
        entra(&win);
        let Ok(Veio::Uma(o)) = grava.try_recv() else { panic!() };
        assert_eq!((o.acao, o.numero), (PERDIDAS, 3));
        assert!(matches!(grava.try_recv(), Ok(Veio::Uma(Oferta { acao: 0, .. }))));
        assert_eq!((CONEXAO.ofertas_perdidas.load(Relaxed), CONEXAO.ofertas[0].load(Relaxed) - vieram), (3, 4));
        assert_eq!(CONEXAO.ofertas_na_fila.load(Relaxed), tinha + 2, "quem grava desconta o que tirou");
        // quem grava morreu: o aviso volta quieto, e se conta
        drop(grava);
        let antes = agora();
        assert_eq!(CONEXAO.ofertas_sem_quem.load(Relaxed), 0);
        entra(&win);
        assert_eq!((CONEXAO.ofertas_sem_quem.load(Relaxed), CONEXAO.ofertas_na_fila.load(Relaxed)), (1, tinha + 2));
        assert!(CONEXAO.chegada[0].quando() >= antes, "cada ativo tem a hora do ultimo aviso dele");
        assert!(CONEXAO.chegada[2].quando() == 0, "do BIT nada chegou");
        assert!(decide.try_recv().is_err(), "nada disto chega a quem decide");
    }

    #[test]
    fn a_consulta_que_falha_nao_e_um_livro_vazio() {
        let (falhas, negativos) = (AtomicU64::new(0), AtomicU64::new(0));
        let q = |r| quantos(r, &falhas, &negativos);
        assert_eq!((q(Ok(50)), q(Ok(0))), (Some(50), Some(0)));
        assert_eq!(q(Err(0x0EED_FADE)), None, "excecao: nao leu, e a volta seguinte le de novo");
        assert_eq!(q(Ok(-2_147_483_647)), Some(0), "o codigo negativo segue como sempre, e se conta");
        assert_eq!((falhas.load(Relaxed), negativos.load(Relaxed)), (1, 1));
    }

    #[test]
    fn a_hora_vai_e_volta() {
        let d = Data { ano: 2026, mes: 12, semana: 2, dia: 15, hora: 11, minuto: 20, segundo: 30, ms: 125 };
        assert_eq!(d.para_ms(), 1_797_344_430_125);
        assert_eq!(Data::de(d.para_ms()), d);
        assert_eq!((dia_de_aaaammdd(19700101), dia_de_aaaammdd(20280229) + 1), (0, dia_de_aaaammdd(20280301)));
    }

    #[test]
    fn a_excecao_da_dll_nao_derruba_o_motor() {
        #[link(name = "kernel32")]
        extern "system-unwind" {
            fn RaiseException(codigo: u32, marcas: u32, n: u32, args: *const usize);
        }
        for k in 0..100i64 {
            assert_eq!(protegido(|| k * 3), Ok(k * 3));
            let e = protegido(|| unsafe {
                RaiseException(0x0EED_FADE, 0, 0, std::ptr::null());
                1
            });
            assert_eq!(e, Err(0x0EED_FADE));
        }
        // numa thread nossa, como a que envia
        let j = std::thread::spawn(|| protegido(|| unsafe {
            RaiseException(0xC000_0005, 0, 0, std::ptr::null());
            1
        }));
        assert_eq!(j.join().unwrap(), Err(0xC000_0005));
    }

    #[test]
    fn os_estados_de_ordem() {
        let final_ = |c: u8| estado(c).map(EstadoOrdem::final_);
        assert!([0, 1, 3, 5, 6, 7, 9, 10, 11, 13, 14, 16, 201, 202, 203, 206, 207].iter().all(|c| final_(*c) == Some(false)));
        assert!([2, 4, 8, 12, 15, 17, 18, 204, 205].iter().all(|c| final_(*c) == Some(true)));
        assert_eq!(estado(200), None);
    }
}
