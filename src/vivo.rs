//! O motor ao vivo: a subida, as threads, a ronda de cada segundo e o fim.
//!
//! A ordem da subida: a DLL, a cotacao, os contratos do dia, a conta, o roteamento, as ordens e a posicao que a corretora ja'
//! tem, o nucleo (o preparo da manha e o que se gravou antes), e so' entao os negocios e os livros.

use crate::agenda::{Agenda, Motor as DaAgenda};
use crate::atraso::Atraso;
use crate::comandos::{Comandos, TROCAR};
use crate::conta::{agenda, candidatos, da_troca, payroll, sem_o_ano, vigente, Modalidade, AGENTE};
use crate::estacoes::{na_pasta, quem_sou, Estacao};
use crate::dll::{agora, estado, Aviso, Contrato, Dll, Ficha, Mao, CONEXAO, ESTADO_DO_ATIVO};
use crate::estado::{retomar, Estado, NaCorretora};
use crate::historia::{dia_de_troca, Historia};
use crate::json::J;
use crate::livros::{pausa, so_gravar, Livros};
use crate::mapa::{Mapa, Pedido as DoMapa};
use crate::mesa::{Herdada, Ns, Papel};
use crate::motor::{acabar, atras_na_fila, decidir, dos_piores, primeira_da_fila, prioridade_do_motor, relogio_fino, Entrada, ACORDADA, DECIDINDO, NA_FILA, NO_AVISO};
use crate::nucleo::Nucleo;
use crate::obj;
use crate::ofertas::{self, Fila, Pedido, Renovar};
use crate::pasta::{gravar, Pasta, OLHAR};
use crate::ponte::{trancar, DaConta, Executor, Fim, Marcada, Ordens, AVISA_DE_FORA, ENVIANDO, OUVINDO};
use crate::registro::{data_e_hora, de_qual, escrever, Foto, Nota};
use crate::relogio::{aaaammdd, dia_de, hms, segundo_do_dia};
use crate::rajada::Rajadas;
use crate::retrato::{despesas, limites, retrato, Perna, Quem, Vista};
use crate::sinais::{Preparo, Resumo};
use crate::tipos::*;
use crate::vigia::{congelou, por_que_nao_sobe, preso, relancar, Batida, Fio, Preco, SUBIR_DE_NOVO, TENTAR_DE_NOVO};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{channel, sync_channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, UNIX_EPOCH};

const S: Ns = 1_000_000_000;

pub struct Opcoes {
    pub modalidade: Modalidade,
    /// liga tudo, mas nenhum sinal opera e nenhuma ordem sai
    pub so_olhar: bool,
    pub minutos: Option<i64>,
    /// AAAAMMDD do pregao anterior: a historia tem de ir ate' ele
    pub anterior: Option<i64>,
    /// onde ficam o registro, o retrato e os pedidos do MCP
    pub pasta: PathBuf,
    /// a historia, o estado, os permanentes e os livros
    pub dados: PathBuf,
    /// a que horas o motor se despede (segundo do dia)
    pub ate: i64,
}

/// Quem leva os pedidos do MCP e os agendados a quem decide.
struct Balcao {
    entrada: Sender<Entrada>,
    notas: Sender<Nota>,
    pasta: PathBuf,
}

impl DaAgenda for Balcao {
    fn atender(&mut self, pedido: J) -> J {
        self.diz("COMANDO_MCP", pedido.get("comandos").to_string());
        let (volta, resposta) = channel();
        let _ = self.entrada.send(Entrada::Pedido(pedido, volta));
        let r = resposta.recv_timeout(Duration::from_secs(5)).unwrap_or(obj! {"ok" => false, "erro" => "o motor nao respondeu em 5 s"});
        self.diz("COMANDO_MCP_RESULTADO", r.to_string());
        r
    }
    fn ativos(&mut self) -> Option<[(i64, bool); N_ATIVOS]> {
        let (manda, chega) = channel();
        let _ = self.entrada.send(Entrada::Fazer(Box::new(move |n, _, t, _, _| {
            let _ = manda.send(Ativo::TODOS.map(|a| (n.mesas[a as usize].posicao, n.negociavel(t, a))));
        })));
        chega.recv_timeout(Duration::from_secs(5)).ok()
    }
    fn retrato(&mut self) -> J {
        ler_json(&self.pasta.join(format!("robo_multi_live_{}.json", aaaammdd(dia_de(agora() / 1_000_000)))))
    }
    fn diz(&mut self, ev: &'static str, obs: String) {
        let _ = self.notas.send(Nota::Linha { t: agora(), ativo: None, ev, obs });
    }
}

/// Os pedidos do MCP e os agendados, um de cada vez. So' depois de `voltou`: antes, eles veriam o motor vazio, e o estado que
/// volta passaria por cima do que mudaram.
fn pedidos(voltou: Receiver<()>, pasta: Pasta, mut agenda: Agenda, mut balcao: impl DaAgenda) {
    if voltou.recv().is_err() {
        return; // a subida nao chegou ao fim
    }
    let mut prox_agenda = 0;
    loop {
        if pasta.olhar(|j| balcao.atender(j)).is_err() {
            thread::sleep(Duration::from_millis(200));
        }
        if let Some(x) = pasta.passou.take() {
            balcao.diz("COMANDO_MCP_VELHO", x);
        }
        let t = agora();
        if t >= prox_agenda {
            // com alguem esperando uma condicao, 5 vezes por segundo
            prox_agenda = t + if agenda.passo(t, &mut balcao) { S / 5 } else { S };
        }
        thread::sleep(OLHAR);
    }
}

/// Porque nao subiu: a subida errada se tenta de novo; a configuracao errada, nao.
enum Falha {
    DeNovo(String),
    Nao(String),
}
use Falha::{DeNovo, Nao};

/// Roda ate' o fim e acaba o processo com o codigo que a linha de comando entende (0 fim; 75 e 77 subir de novo, a segunda
/// sem que nada tenha caido; 76 outra conta).
pub fn motor(o: Opcoes) -> ! {
    prioridade_do_motor();
    relogio_fino();
    let (notas, rx) = channel();
    let (tela, linhas) = sync_channel::<String>(1000);
    let mapa: Arc<Mutex<Mapa>> = Arc::default();
    let arquivo = o.pasta.join("robo_multi_log.csv");
    // a tela numa thread so' dela: uma janela parada segura quem escreve nela
    thread::spawn(move || {
        for l in linhas {
            let _ = writeln!(std::io::stdout(), "{l}");
        }
    });
    let registro = {
        let mapa = mapa.clone();
        thread::spawn(move || {
            atras_na_fila();
            escrever(rx, &arquivo, mapa, tela)
        })
    };
    // o fim que nao depende de ninguem: presa em qualquer chamada, a sessao da DLL tem de estar livre para a rotina da noite
    let (hora, minutos, comecou) = (o.ate, o.minutos, Instant::now());
    let fim = notas.clone();
    let mut batida = Batida::default();
    thread::spawn(move || loop {
        thread::sleep(Duration::from_secs(1));
        let no_ar = comecou.elapsed();
        let (obs, codigo) = if passou_da_hora(segundo_do_dia(agora() / 1_000_000), hora, no_ar.as_secs() as i64, minutos) {
            ("*** nao acabou na hora: encerrado a' forca ***", 0)
        } else if batida.parou(no_ar, VOLTAS.load(Relaxed)) {
            ("*** preso numa chamada ha' 5 min: o motor sobe de novo ***", SUBIR_DE_NOVO)
        } else {
            continue;
        };
        let _ = fim.send(Nota::Linha { t: agora(), ativo: None, ev: "RTRADER_FIM", obs: obs.into() });
        thread::sleep(Duration::from_secs(2));
        acabar(codigo)
    });
    let mut m = Vivo { notas, mapa, dll: None, threads: vec![], o };
    let codigo = match m.rodar() {
        Ok(c) => c,
        Err(DeNovo(e)) => {
            m.diz("SUBIDA_FALHOU", format!("{e}; sobe de novo"));
            TENTAR_DE_NOVO
        }
        Err(Nao(e)) => {
            m.diz("SUBIDA_FALHOU", e);
            1
        }
    };
    m.diz("RTRADER_FIM", format!("codigo {codigo}"));
    if let Some(d) = m.dll {
        // a DLL as vezes nao volta do fim: espera um pouco e sai
        let j = thread::spawn(move || d.sair());
        ate(Duration::from_secs(4), || j.is_finished().then_some(()));
    }
    drop(m);
    ate(Duration::from_secs(2), || registro.is_finished().then_some(()));
    thread::sleep(Duration::from_millis(100));
    acabar(codigo)
}

/// Espera a cotacao conectar. `ve` = (conectou, o estado do login, o da ativacao). A recusa que dura `firme` acaba a subida:
/// de novo com a mesma senha daria no mesmo, e senha errada repetida bloqueia a conta.
fn espera_a_cotacao(quanto: Duration, firme: Duration, ve: impl Fn() -> (bool, i32, i32)) -> Result<(), Falha> {
    let mut desde = Instant::now();
    ate(quanto, || {
        let porque = match ve() {
            (true, ..) => return Some(Ok(())),
            (_, 1, _) => "o servidor recusou o usuario da DLL: confira PROFIT_USER",
            (_, 2, _) => "o servidor recusou a senha da DLL: confira PROFIT_PASS",
            (_, 3, _) => "a senha da DLL esta' bloqueada: fale com a Nelogica",
            (_, 4, _) => "a senha da DLL esta' vencida: troque-a e atualize PROFIT_PASS",
            (_, _, 1) => "a licenca da DLL nao esta' ativa: confira PROFIT_KEY",
            _ => {
                desde = Instant::now();
                return None;
            }
        };
        (desde.elapsed() >= firme).then(|| Err(Nao(porque.into())))
    }).unwrap_or_else(|| Err(DeNovo("a cotacao nao conectou em 60 s".into())))
}

/// Passou 1 minuto da hora de acabar e o programa ainda esta' aqui (`no_ar` = ha' quantos segundos ele subiu)?
fn passou_da_hora(agora: i64, hora: i64, no_ar: i64, minutos: Option<i64>) -> bool {
    match minutos {
        Some(m) => no_ar >= m * 60 + 120, // conta desde antes da subida, que leva ate' um minuto
        None => agora >= hora + 60 && no_ar >= 60,
    }
}

/// A thread que parou e sem a qual o motor nao opera. As dos livros so' gravam: sem elas o pregao segue.
fn caiu(threads: &[(&'static str, JoinHandle<()>)]) -> Option<&'static str> {
    threads.iter().find(|x| !matches!(x.0, "livros" | "ofertas") && x.1.is_finished()).map(|x| x.0)
}

/// Uma das que so' gravam parou, e ainda nao se disse.
fn parou_de_gravar(threads: &[(&'static str, JoinHandle<()>)], ditas: &mut Vec<&'static str>) -> Option<&'static str> {
    let nome = threads.iter().find(|x| matches!(x.0, "livros" | "ofertas") && x.1.is_finished() && !ditas.contains(&x.0))?.0;
    ditas.push(nome);
    Some(nome)
}

/// O que ja' se disse que falta na gravacao das ofertas: os avisos que nao couberam na fila, os que nao acharam quem gravasse, e as paginas do
/// livro inteiro que nao se entenderam.
#[derive(Default)]
struct Faltas([u64; 3]);

impl Faltas {
    /// Os numeros de agora, desde a subida. Devolve o que dizer do que aumentou.
    fn novas(&mut self, sao: [u64; 3]) -> Vec<String> {
        let antes = std::mem::replace(&mut self.0, sao);
        let texto = ["avisos nao couberam na fila", "avisos nao acharam quem gravasse", "paginas do livro inteiro nao se entenderam"];
        (0..3).filter(|&i| sao[i] > antes[i]).map(|i| format!("*** {} {}: faltam na gravacao ***", sao[i] - antes[i], texto[i])).collect()
    }
}

/// Repete o que falhou, a cada `espera`, ate' dar certo ou o motor acabar.
fn insistir(espera: Duration, acabou: &AtomicBool, mut faz: impl FnMut() -> std::io::Result<()>, mut falhou: impl FnMut(std::io::Error)) {
    while let Err(e) = faz() {
        falhou(e);
        let volta = Instant::now() + espera;
        while Instant::now() < volta {
            if acabou.load(Relaxed) {
                return;
            }
            thread::sleep(Duration::from_millis(20));
        }
    }
}

/// Tenta a cada 20 ms ate' dar ou passar o tempo. So' quem sobe e vigia espera assim: cada tentativa conta como uma volta dele.
fn ate<T>(quanto: Duration, mut f: impl FnMut() -> Option<T>) -> Option<T> {
    let fim = Instant::now() + quanto;
    loop {
        VOLTAS.fetch_add(1, Relaxed);
        if let Some(x) = f() {
            return Some(x);
        }
        if Instant::now() >= fim {
            return None;
        }
        thread::sleep(Duration::from_millis(20));
    }
}

fn mudou_em(p: &Path) -> Option<Ns> {
    Some(std::fs::metadata(p).ok()?.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_nanos() as Ns)
}
#[cfg(windows)]
fn so_eu(p: &Path) -> std::io::Result<std::fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    std::fs::OpenOptions::new().create(true).truncate(false).write(true).share_mode(0).open(p)
}
#[cfg(not(windows))]
fn so_eu(p: &Path) -> std::io::Result<std::fs::File> {
    std::fs::File::create(p)
}
fn ler_json(p: &Path) -> J {
    std::fs::read_to_string(p).ok().and_then(|t| J::ler(t.trim_start_matches('\u{feff}')).ok()).unwrap_or(J::Nulo)
}
fn hoje() -> i64 {
    dia_de(agora() / 1_000_000)
}

/// O que a thread que decide entrega a cada segundo.
struct Instantaneo {
    vista: Vista,
    estado: Estado,
    /// so' quando mudou
    permanentes: Option<String>,
}

struct Vivo {
    o: Opcoes,
    notas: Sender<Nota>,
    mapa: Arc<Mutex<Mapa>>,
    dll: Option<Dll>,
    threads: Vec<(&'static str, JoinHandle<()>)>,
}

/// A conta em que o motor esta'.
struct Sessao {
    est: Estacao,
    modo: Modalidade,
    la: Mao,
    avisos: Sender<Aviso>,
    vista: Arc<Mutex<DaConta>>,
    quem: Quem,
    arq_estado: PathBuf,
    dia: i64,
    trocou: bool,
}

impl Vivo {
    fn diz(&self, ev: &'static str, obs: String) {
        let _ = self.notas.send(Nota::Linha { t: agora(), ativo: None, ev, obs });
    }
    fn dado(&self, nome: &str) -> PathBuf {
        self.o.dados.join(nome)
    }

    fn rodar(&mut self) -> Result<i32, Falha> {
        let var = |n: &str| std::env::var(n).ok().filter(|v| !v.trim().is_empty()).ok_or_else(|| Nao(format!("falta a variavel {n}")));
        let maquina = var("COMPUTERNAME")?;
        let est = quem_sou(&self.o.pasta, &maquina, std::env::var("ESTACAO_CREDENCIAIS").ok().as_deref()).map_err(Nao)?;
        let hoje = hoje();
        let aaaammdd_hoje = aaaammdd(hoje);
        let mut modo = self.o.modalidade;
        let calendario = ler_json(&self.o.pasta.join("payroll_calendario.json"));
        if modo == Modalidade::Real && payroll(&calendario, aaaammdd_hoje) {
            modo = Modalidade::Simulador;
            self.diz("PAYROLL", "hoje sai o payroll dos EUA: a conta de subida e' o simulador".into());
        }
        if modo == Modalidade::Real && sem_o_ano(&calendario, aaaammdd_hoje) {
            self.diz("PAYROLL", "*** o payroll_calendario.json nao tem as datas deste ano: se hoje for dia de payroll, troque para o simulador ***".into());
        }
        let (conta, corretora) = est.conta(modo);
        let quem = (conta.to_string(), corretora);
        std::fs::create_dir_all(self.dado("livros")).map_err(|e| Nao(format!("{}: {e}", self.o.dados.display())))?;
        // uma licenca = uma sessao: o arquivo aberto sem dividir com ninguem e' a trava, e o Windows a solta quando o processo acaba
        let _trava = so_eu(&self.dado("rtrader.trava")).map_err(|e| Nao(format!("ja' ha' um RTrader no ar ({e})")))?;
        self.diz("RTRADER", format!("subindo na {} conta {conta}@{corretora} ({}){}", est.chave, modo.nome(),
                                    if self.o.so_olhar { " SO' OLHANDO: nenhuma ordem sai" } else { "" }));
        // a Estacao 1 manda nos limites: aqui so' se avisa, quem os copia e' a atualizacao da manha
        if let Some(d) = Some(&est).filter(|e| !e.publica).and_then(|_| na_pasta(&self.o.pasta).ok())
            .map(|l| l.difere(&std::fs::read_to_string(self.dado("permanentes.txt")).unwrap_or_default(), env!("CARGO_PKG_VERSION"))).filter(|d| !d.is_empty()) {
            self.diz("LIMITES_DIFERENTES", format!("*** esta estacao esta' diferente da Estacao 1: {} ***", d.join("; ")));
        }

        // ------------------------------------------------------------------------------------ a DLL e a cotacao
        let (entrada, da_dll) = channel::<Entrada>();
        let (avisos, rx_avisos) = channel::<Aviso>();
        let dll = Dll::carregar(&var("PROFIT_DLL_PATH")?, entrada.clone(), avisos.clone()).map_err(Nao)?;
        self.dll = Some(dll);
        dll.entrar(&var("PROFIT_KEY")?, &var("PROFIT_USER")?, &var("PROFIT_PASS")?).map_err(|e| DeNovo(format!("login na DLL: {e}")))?;
        espera_a_cotacao(Duration::from_secs(60), Duration::from_secs(10),
                         || (CONEXAO.cotacao(), CONEXAO.estados[0].load(Relaxed), CONEXAO.estados[3].load(Relaxed)))?;
        self.diz("COTACAO", "conectada".into());

        // ------------------------------------------------------------------------------------ os contratos do dia
        let tickers = self.contratos(dll, &rx_avisos, aaaammdd_hoje)?;
        // de alguns outros so' se grava o livro, para os estudos (sem o arquivo, nenhum)
        let tambem = so_gravar(&std::fs::read_to_string(self.o.pasta.join("so_gravar.txt")).unwrap_or_default(), &tickers);
        dll.fixar(&tickers, &tambem).map_err(DeNovo)?;

        // ------------------------------------------------------------------------------------ a conta
        ate(Duration::from_secs(40), || dll.contas().contains(&quem).then_some(()))
            .ok_or_else(|| DeNovo(format!("a conta {conta}@{corretora} nao apareceu em 40 s")))?;
        let la = Mao::nova(dll, conta, corretora, &var("PROFIT_SENHA_ROTEAMENTO")?);
        let arq_estado = self.dado(&format!("estado_{conta}_{corretora}.json"));
        let guardado = ler_json(&arq_estado);
        let (comum, prazo) = (Duration::from_secs(30), espera_o_servidor(&guardado, hoje));
        let ligou = |quanto| ate(quanto, || CONEXAO.roteia().then_some(())).is_some();
        let mut no_ar = ligou(comum);
        if !no_ar && prazo > comum {
            self.diz("ROTEAMENTO", "*** nao conectou em 30 s, e ha' posicao ou ordem de antes: espera ate' 10 min para ler a conta ***".into());
            no_ar = ligou(prazo - comum);
        }
        if !no_ar {
            // subir de novo nao ajuda: a DLL segue tentando sozinha
            self.diz("ROTEAMENTO", format!("*** nao conectou em {} s (estado {}): sobe assim mesmo; ate' conectar, ordem nao sai ***", prazo.as_secs(), CONEXAO.roteamento()));
        }
        self.anunciar(modo, &quem);

        // ------------------------------------------------------------------------------------ o que ja' existe la'
        let (ja, sobras) = self.ordens_de_antes(&la, &guardado, hoje);
        let (tem, vivas) = self.o_que_ha(&la, &guardado, &tickers, hoje, &sobras);

        // ------------------------------------------------------------------------------------ as threads
        let (saida, rx_saida) = channel();
        let (tx_fim, rx_fim) = channel::<Fim>();
        let (voltou, espera_voltar) = channel();
        let vista_conta = self.ligar(dll, entrada.clone(), da_dll, avisos.clone(), rx_avisos, saida, rx_saida, tx_fim, espera_voltar, modo, &quem, &ja,
                                     &la, [&tickers[..], &tambem].concat());

        let preparo = self.preparo(hoje);
        let so_olhar = self.o.so_olhar;
        let (feito, espera) = channel();
        // as identidades novas nunca repetem as das ordens de antes
        let (primeira, mapa) = ((agora() / S) as Ref, self.mapa.clone());
        let _ = entrada.send(Entrada::Fazer(Box::new(move |n, c, t, out, fatos| {
            n.comecar_em(primeira);
            n.preparar(hoje, preparo);
            herdar(n, &mapa, t, &vivas);
            retomar(n, c, &guardado, t, tem, out, fatos);
            if so_olhar {
                n.ligado = [false; N_DONOS];
            }
            let _ = feito.send(());
        })));
        espera.recv_timeout(Duration::from_secs(5)).map_err(|_| DeNovo("a thread que decide nao respondeu".into()))?;
        let _ = voltou.send(());

        let recusados = dll.assinar().map_err(DeNovo)?;
        self.diz("ASSINADOS", tickers.join(" "));
        if !tambem.is_empty() {
            self.diz("LIVROS_SO_GRAVADOS", format!("{} | {}", tambem.join(" "), if recusados.is_empty() { "todos assinados".into() } else {
                format!("*** a DLL recusou {} ***", recusados.join("; "))
            }));
        }

        let quem = Quem { conta: format!("{conta}@{corretora}"), real: modo.dinheiro(), tickers };
        let r = self.ronda(Sessao { est, modo, la, avisos, vista: vista_conta, quem, arq_estado, dia: hoje, trocou: false }, &entrada, &rx_fim);
        let _ = entrada.send(Entrada::Parar);
        Ok(r)
    }

    /// Uma ordem que a corretora recusa em cada ativo: a DLL cria o caminho dela antes da primeira de verdade.
    fn aquecer(&self, entrada: &Sender<Entrada>) {
        let notas = self.notas.clone();
        let _ = entrada.send(Entrada::Fazer(Box::new(move |n, _, t, out, _| {
            let obs = n.abrir_caminhos(t, out).err().unwrap_or("1 a R$ 0.01 em cada ativo: a corretora recusa e o caminho fica criado");
            let _ = notas.send(Nota::Linha { t, ativo: None, ev: "AQUECIMENTO_ROTEAMENTO", obs: obs.into() });
        })));
    }

    /// A conta da sessao, para quem le o registro.
    fn anunciar(&self, modo: Modalidade, quem: &(String, i32)) {
        let (conta, corretora) = (&quem.0, quem.1);
        self.diz("LIMITE_PERDA_CONTA", format!("disjuntor global da conta {conta}@{corretora}: R$ {} ({}) - ajustavel ao vivo com set_global",
                 modo.ajustes().perda_maxima_dia_global, if modo.dinheiro() { "CONTA REAL" } else { "simulador" }));
        let sessoes = self.o.pasta.join("robo_multi_sessoes.csv");
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(sessoes) {
            let _ = f.write_all(format!("{},{conta},{corretora}\r\n", data_e_hora(agora())).as_bytes());
        }
    }

    /// A posicao que a corretora mostra agora em cada ativo.
    fn posicoes(&self, la: &Mao, guardado: &J, tickers: &[String; N_ATIVOS], hoje: i64) -> [NaCorretora; N_ATIVOS] {
        let (havia, desde) = (tinha_posicao(guardado, hoje), Instant::now());
        ate(Duration::from_secs(8), || {
            sabe_a_posicao(havia, Ativo::TODOS.map(|a| la.posicao(a).ok().map(|p| p.posicao)), desde.elapsed()).then_some(())
        });
        Ativo::TODOS.map(|a| {
            let p = la.posicao(a);
            self.diz("POSICAO_NA_SUBIDA", format!("{} {}: {}", a.nome(), tickers[a as usize], match &p {
                Ok(p) => format!("{} a {}; hoje comprou {} e vendeu {}", p.posicao, p.medio, p.compras.0, p.vendas.0),
                Err(e) => format!("*** a corretora nao respondeu ({e}): nao se sabe; o que havia fica guardado ate' ela mostrar ***"),
            }));
            p.map_or(NaCorretora::default(), |p| NaCorretora { posicao: p.posicao, medio: p.medio, compras: p.compras, vendas: p.vendas })
        })
    }

    /// As posicoes, e as ordens de antes que ainda estao vivas. Se uma delas executou enquanto se lia, a posicao se le' de novo: a
    /// execucao contaria duas vezes, ou nenhuma.
    fn o_que_ha(&self, la: &Mao, guardado: &J, tickers: &[String; N_ATIVOS], hoje: i64, sobras: &[Sobra])
                -> ([NaCorretora; N_ATIVOS], Vec<(i64, Herdada)>) {
        let executadas = |v: &[(i64, Herdada)]| v.iter().map(|x| (x.0, x.1.executada)).collect::<Vec<_>>();
        let mut antes = herdadas(sobras, |l| la.ordem(l));
        for _ in 0..3 {
            let tem = self.posicoes(la, guardado, tickers, hoje);
            let depois = herdadas(sobras, |l| la.ordem(l));
            if executadas(&antes) == executadas(&depois) {
                return (tem, depois);
            }
            self.diz("ORDEM_NA_SUBIDA", "uma ordem de antes mudou enquanto se lia a posicao: lendo de novo".into());
            ate(Duration::from_secs(4), || None::<()>); // a posicao que a corretora mostra anda atras da execucao
            antes = depois;
        }
        let tem = self.posicoes(la, guardado, tickers, hoje);
        (tem, herdadas(sobras, |l| la.ordem(l)))
    }

    /// Pergunta a' DLL pelos contratos possiveis e escolhe os de hoje; o que ela nao disser vem do que se sabia.
    fn contratos(&self, dll: Dll, rx: &Receiver<Aviso>, hoje: i64) -> Result<[String; N_ATIVOS], Falha> {
        let pedidos: Vec<String> = Ativo::TODOS.iter().flat_map(|a| candidatos(*a, hoje)).collect();
        for t in &pedidos {
            if let Err(e) = dll.pedir_contrato(t) {
                self.diz("CONTRATO", format!("{t}: {e}"));
            }
        }
        let mut vieram: Vec<Contrato> = vec![];
        let mut calada = Instant::now();
        // dos que ja' venceram ela nao fala: basta cada ativo ter um que vale e mais nada chegar por 1,5 s
        ate(Duration::from_secs(10), || {
            let antes = vieram.len();
            vieram.extend(rx.try_iter().filter_map(|a| if let Aviso::Contrato(c) = a { Some(c) } else { None }));
            if vieram.len() > antes {
                calada = Instant::now();
            }
            let tem = Ativo::TODOS.iter().all(|a| vieram.iter().any(|c| c.ticker.starts_with(a.nome()) && c.vence >= hoje));
            (tem && calada.elapsed() > Duration::from_millis(1500)).then_some(())
        });
        let sabidos = ler_json(&self.o.pasta.join("contratos_validade.json"));
        let todos: Vec<(String, i64)> = pedidos.iter().filter_map(|t| {
            let da_dll = vieram.iter().find(|c| c.ticker == *t && c.vence > 0).map(|c| c.vence);
            let vence = da_dll.or_else(|| sabidos.get(t).texto().replace('-', "").parse().ok())?;
            Some((t.clone(), vence))
        }).collect();
        let mut tickers: [String; N_ATIVOS] = Default::default();
        for a in Ativo::TODOS {
            let (t, troca) = vigente(a, &todos, hoje).ok_or_else(|| DeNovo(format!("nao sei o contrato vigente do {}", a.nome())))?;
            let vence = todos.iter().find(|x| x.0 == t).map_or(0, |x| x.1);
            let c = vieram.iter().find(|c| c.ticker == t);
            self.diz("CONTRATO", format!("{}: {t} vence {vence}{}{}", a.nome(), da_troca(troca, vence, hoje),
                     if c.is_none() { " (a DLL nao respondeu: do arquivo)" } else { "" }));
            // o tick e o ponto do codigo contra os da DLL: errados, toda conta de risco sairia errada
            if let Some(c) = c.filter(|c| c.tick > 0.0 && c.multiplicador > 0.0) {
                if (c.tick - a.tick()).abs() > 1e-9 || (c.multiplicador - a.reais_por_ponto()).abs() > 1e-9 {
                    self.diz("CONTRATO_DIVERGE", format!("{t}: a DLL diz tick {} e R$ {} por ponto; o motor usa {} e {}", c.tick, c.multiplicador,
                                                         a.tick(), a.reais_por_ponto()));
                }
            }
            tickers[a as usize] = t;
        }
        Ok(tickers)
    }

    /// As ordens que a corretora ja' tem: as nossas, de uma sessao que caiu, sao canceladas; as outras ficam como estao. Devolve tambem
    /// as nossas cujo cancelamento ninguem confirmou.
    fn ordens_de_antes(&self, la: &Mao, guardado: &J, hoje: i64) -> (Vec<Ficha>, Vec<Sobra>) {
        let nossas = if guardado.get("dia").int() == Some(hoje) { guardado.get("nossas").lista() } else { &[] };
        // a lista chega aos poucos: vale quando para de crescer
        let (mut antes, mut desde) = (usize::MAX, Instant::now());
        ate(Duration::from_secs(10), || {
            let n = la.ordens().len();
            if n != antes {
                (antes, desde) = (n, Instant::now());
            }
            (desde.elapsed() > Duration::from_secs(if nossas.is_empty() { 1 } else { 3 })).then_some(())
        });
        let ordens = la.ordens();
        let (mut vivas, mut sobras) = (Vec::<i64>::new(), Vec::<Sobra>::new());
        for f in ordens.iter().filter(|f| estado(f.estado) == Some(EstadoOrdem::Viva)) {
            let qual = qual_nossa(nossas, f).filter(|_| !self.o.so_olhar);
            let nossa = qual.is_some();
            self.diz("ORDEM_NA_SUBIDA", format!("id={} {} {} {} a {} (disparo {}): {}", f.local, f.ticker, if f.lado > 0 { "COMPRA" } else { "VENDA" },
                     f.qtd - f.executada, f.preco, f.disparo, if nossa { "do motor; cancelando" } else { "de fora; fica como esta'" }));
            if let (Some(j), Some(a)) = (qual, f.ativo) {
                let mesa = guardado.get("mesas").lista().iter().find(|m| m.get("ativo").texto() == a.nome());
                let dono = mesa.and_then(|m| Dono::TODOS.into_iter().find(|d| d.nome() == m.get("dono").texto()));
                sobras.push((f.local, papel_de(j, mesa.and_then(|m| m.get("posicao").int()).unwrap_or(0)), dono));
            }
            if nossa {
                vivas.push(f.local);
            }
        }
        let mut pedido = None::<Instant>;
        let foram = ate(Duration::from_secs(8), || {
            vivas.retain(|l| !la.ordem(*l).and_then(|f| estado(f.estado)).is_some_and(EstadoOrdem::final_));
            if vivas.is_empty() {
                return Some(());
            }
            if pedido.is_none_or(|p| p.elapsed() > Duration::from_millis(1500)) {
                pedido = Some(Instant::now());
                for l in &vivas {
                    let _ = la.cancelar(*l);
                }
            }
            None
        });
        if foram.is_none() {
            self.diz("ORDEM_NA_SUBIDA", format!("*** {} ordem(ns) do motor sem confirmacao de cancelamento em 8 s: ele assume cada uma, insiste no \
                                                 cancelamento e nao poe outra igual ate' ela acabar ***", vivas.len()));
        }
        sobras.retain(|s| vivas.contains(&s.0));
        (la.ordens(), sobras)
    }

    #[allow(clippy::too_many_arguments)]
    fn ligar(&mut self, dll: Dll, entrada: Sender<Entrada>, da_dll: Receiver<Entrada>, avisos: Sender<Aviso>, rx_avisos: Receiver<Aviso>,
             saida: Sender<crate::motor::Ordem>, rx_saida: Receiver<crate::motor::Ordem>, fim: Sender<Fim>, voltou: Receiver<()>, modo: Modalidade,
             quem: &(String, i32), ja: &[Ficha], mao: &Mao, dos_livros: Vec<String>) -> Arc<Mutex<DaConta>> {
        let mut nova = |nome: &'static str, f: Box<dyn FnOnce() + Send>| {
            let j = thread::Builder::new().name(nome.into()).spawn(f).expect("o Windows nao criou a thread");
            self.threads.push((nome, j));
        };
        // quem decide
        let (mut n, mut c) = zerado(modo, &self.o.dados, &self.notas);
        let notas = self.notas.clone();
        nova("decide", Box::new(move || {
            primeira_da_fila();
            decidir(&mut n, &mut c, &mut Atraso::novo(AGENTE), da_dll, saida, ACORDADA, agora, |t, f, n| {
                MUDOU.store(true, Relaxed);
                let _ = notas.send(Nota::Fato(t, f.clone(), Foto::de(n, de_qual(f))));
            });
        }));
        // quem envia
        let conta = Marcada { conta: mao.clone(), desde: &ENVIANDO, agora };
        let e = Executor { conta, mapa: self.mapa.clone(), motor: entrada.clone(), avisos, notas: self.notas.clone(), fim, agora,
                           so_olhar: self.o.so_olhar };
        nova("envia", Box::new(move || {
            primeira_da_fila();
            e.rodar(rx_saida, ACORDADA, &ACABOU);
        }));
        // quem ouve a corretora
        let conta = Marcada { conta: mao.clone(), desde: &OUVINDO, agora };
        let ordens = Ordens::novas(conta, self.mapa.clone(), entrada.clone(), self.notas.clone(), quem.clone(), agora, ja);
        let vista = ordens.vista.clone();
        nova("ordens", Box::new(move || ordens.rodar(rx_avisos, ACORDADA)));
        // os pedidos do MCP
        // Um ensaio nao consome pedidos, nem marca agendamentos de producao como executados.
        if !self.o.so_olhar {
            let (pasta, agenda) = (Pasta::nova(&self.o.pasta), Agenda::nova(&self.o.pasta));
            let balcao = Balcao { entrada: entrada.clone(), notas: self.notas.clone(), pasta: self.o.pasta.clone() };
            nova("pedidos", Box::new(move || pedidos(voltou, pasta, agenda, balcao)));
        }
        // os livros
        let (notas, pasta) = (self.notas.clone(), self.o.dados.join("livros"));
        let (das_ofertas, vao, do_motor) = (notas.clone(), pasta.clone(), dos_livros[..N_ATIVOS].join("_"));
        nova("livros", Box::new(move || {
            atras_na_fila();
            // cada tentativa abre um arquivo novo: o que ja' se gravou fica
            let grava = || -> std::io::Result<()> {
                let nome = nome_do_livro(agora(), &dos_livros.join("_"));
                let mut l = Livros::novo(BufWriter::with_capacity(1 << 18, std::fs::File::create(pasta.join(nome))?), &dos_livros)?;
                let (mut leitura, mut disco, mut conta) = (Duration::ZERO, Instant::now(), Instant::now());
                // livros lidos, voltas que leram algum, o tempo somado e o pior: uma linha a cada 5 min
                let (mut lidos, mut voltas, mut soma, mut pior) = (0, 0u32, Duration::ZERO, Duration::ZERO);
                while !ACABOU.load(Relaxed) {
                    thread::sleep(pausa(leitura));
                    let t = Instant::now();
                    let n = l.volta(|casa, lado, out| dll.livro(casa, lado, out), agora())?;
                    leitura = t.elapsed();
                    if n > 0 {
                        (lidos, voltas, soma, pior) = (lidos + n, voltas + 1, soma + leitura, pior.max(leitura));
                    }
                    if disco.elapsed() >= Duration::from_secs(5) {
                        l.descarregar()?;
                        disco = Instant::now();
                    }
                    if conta.elapsed() >= Duration::from_secs(300) {
                        if voltas > 0 {
                            let (falhas, neg) = (CONEXAO.niveis_falharam.load(Relaxed), CONEXAO.niveis_negativos.load(Relaxed));
                            let da_dll = if falhas + neg == 0 { String::new() } else {
                                format!("; a DLL falhou em {falhas} consultas e deu codigo negativo em {neg}")
                            };
                            let obs = format!("{lidos} livros em {voltas} leituras: {} us em media, a pior {} us; {} relidos desde a subida{da_dll}",
                                              (soma / voltas).as_micros(), pior.as_micros(), l.relidos);
                            let _ = notas.send(Nota::Linha { t: agora(), ativo: None, ev: "LIVRO_LEITURA", obs });
                        }
                        (lidos, voltas, soma, pior, conta) = (0, 0, Duration::ZERO, Duration::ZERO, Instant::now());
                    }
                }
                l.descarregar()
            };
            insistir(Duration::from_secs(60), &ACABOU, grava, |e| {
                let obs = format!("{e}; tenta de novo em 1 min, e o pregao segue");
                let _ = notas.send(Nota::Linha { t: agora(), ativo: None, ev: "LIVRO_NAO_GRAVADO", obs });
            });
        }));
        // o livro ordem a ordem, noutra thread e noutro arquivo: um nao segura o outro. E' ela quem o pede a' DLL, quando o operador muda
        // o ajuste ou quando faltaram avisos: uma chamada que nao volte para so' esta gravacao
        let (para, vem) = channel();
        dll.gravar_ofertas(para);
        nova("ofertas", Box::new(move || {
            atras_na_fila();
            let diz = |ev, obs| {
                let _ = das_ofertas.send(Nota::Linha { t: agora(), ativo: None, ev, obs });
            };
            let mut pedido = Pedido::novo(std::env::var("RT_QUEDAS").ok().and_then(|x| x.trim().parse().ok()).unwrap_or(0));
            let mut renovar: [Renovar; N_ATIVOS] = Default::default();
            let mut pede = |filas: &[Fila; N_ATIVOS]| {
                let quantos = OFERTAS_DE.load(Relaxed);
                if let Some(x) = pedido.muda(quantos, |n| dll.ofertas(n)) {
                    diz("LIVRO_DE_OFERTAS", x);
                }
                for (a, r) in Ativo::TODOS.into_iter().zip(&mut renovar).take(quantos.max(0) as usize) {
                    if let Some(x) = r.olha(agora(), &filas[a as usize], PARADA.load(Relaxed), || dll.renovar_ofertas(a)) {
                        diz("LIVRO_DE_OFERTAS", format!("{}: {x}", a.nome()));
                    }
                }
            };
            let abre = || {
                let nome = nome_do_livro(agora(), &format!("{do_motor}_ofertas"));
                std::fs::File::create(vao.join(nome)).map(|f| BufWriter::with_capacity(1 << 18, f))
            };
            insistir(Duration::from_secs(60), &ACABOU, || ofertas::gravar(&vem, &CONEXAO.ofertas_na_fila, &ACABOU, &mut pede, abre), |e| {
                diz("LIVRO_NAO_GRAVADO", format!("o de ofertas: {e}; tenta de novo em 1 min, e o pregao segue"));
            });
        }));
        vista
    }

    /// O preparo so' interessa aos sinais: sem nenhum no motor, nao se fala dele.
    fn diz_dos_sinais(&self, obs: String) {
        if N_SINAIS > 0 {
            self.diz("PREPARO_DOS_SINAIS", obs);
        }
    }

    /// O preparo da manha, se a historia vai ate' o pregao anterior.
    fn preparo(&self, hoje: i64) -> Preparo {
        let h = Historia::ler(&self.dado("historia.txt"));
        let ultimo = h.ultimo_antes(hoje);
        let serve = match self.o.anterior {
            Some(a) => ultimo.map(aaaammdd) == Some(a),
            None => ultimo.is_some_and(|u| hoje - u <= 5),
        };
        let r = if serve { h.preparo(hoje, dia_de_troca(hoje)) } else { Err(format!("a historia vai ate' {:?} e o pregao anterior e' {:?}",
                                                                                ultimo.map(aaaammdd), self.o.anterior)) };
        match r {
            Ok(p) => {
                self.diz_dos_sinais(format!("u {} | historia ate' {}", p.u, ultimo.map_or(0, aaaammdd)));
                p
            }
            Err(e) => {
                self.diz_dos_sinais(format!("*** os sinais nao operam: {e} ***"));
                Preparo::default()
            }
        }
    }

    fn tirar(&self, entrada: &Sender<Entrada>) -> Option<Instantaneo> {
        // Uma unica resposta. Quem pede reserva o espaco antes de entrar na fila de decisao.
        let (manda, chega) = sync_channel(1);
        let _ = entrada.send(Entrada::Fazer(Box::new(move |n, c, t, _, fatos| {
            n.conferir_a_fita(fatos);
            let permanentes = c.gravar.then(|| c.permanentes());
            let _ = manda.try_send(Instantaneo { vista: Vista::de(n, t), estado: Estado::de(n, c, t), permanentes });
        })));
        chega.recv_timeout(Duration::from_secs(5)).ok()
    }

    // ------------------------------------------------------------------------------------------------ a ronda
    fn ronda(&self, mut s: Sessao, entrada: &Sender<Entrada>, rx_fim: &Receiver<Fim>) -> i32 {
        let dia = s.dia;
        atras_na_fila();
        let comecou = agora();
        let (mut prox_foto, mut prox_vigia, mut prox_minuto) = (0, 0, comecou + 5 * S);
        let mut preparo_em = mudou_em(&self.dado("historia.txt"));
        let (mut com_agenda, mut aquecido) = (false, false);
        let mut rajadas = Rajadas::default();
        let (mut cotacao, mut ordens) = (Fio::default(), Fio::default());
        let mut corretoras = CONEXAO.corretoras.load(Relaxed);
        let mut congelada = i64::MIN / 2;
        let voltou = || {
            let _ = entrada.send(Entrada::Fazer(Box::new(|n, _, t, out, fatos| n.servidor_voltou(t, out, fatos))));
        };
        let vivo = self.o.pasta.join(format!("robo_multi_live_{}.json", aaaammdd(dia)));
        let (mut aj, mut sinais, mut faltas, mut paradas) = (s.modo.ajustes(), String::new(), Faltas::default(), vec![]);
        let (mut precos, mut prox_preco): ([Preco; N_ATIVOS], Ns) = (Default::default(), 0);
        let codigo = loop {
            thread::sleep(Duration::from_millis(20));
            VOLTAS.fetch_add(1, Relaxed);
            let t = agora();
            if let Ok(f) = rx_fim.try_recv() {
                self.diz("ENCERRAR_PEDIDO", format!("codigo {} {} {}", f.codigo, f.conta.as_deref().unwrap_or(""), f.motivo));
                if f.codigo == TROCAR {
                    if let Some(m) = f.conta.as_deref().and_then(Modalidade::de) {
                        self.trocar(&mut s, m, entrada, &vivo);
                    }
                    prox_foto = 0;
                    continue;
                }
                if let Some(c) = f.conta {
                    let _ = gravar(&self.o.pasta.join("conta_proxima.txt"), &c);
                }
                break f.codigo;
            }
            if let Some(nome) = caiu(&self.threads) {
                self.diz("THREAD_CAIU", format!("*** a thread '{nome}' parou: o motor sobe de novo ***"));
                break SUBIR_DE_NOVO;
            }
            if let Some(nome) = parou_de_gravar(&self.threads, &mut paradas) {
                self.diz("LIVRO_NAO_GRAVADO", format!("*** a thread '{nome}' parou: {} nao se grava mais ate' a proxima subida, e o pregao segue ***",
                                                      if nome == "livros" { "o livro por preco" } else { "o livro ordem a ordem" }));
            }
            self.precos(t, &mut precos, &mut prox_preco);
            if segundo_do_dia(t / 1_000_000) >= self.o.ate && self.o.minutos.is_none() || self.o.minutos.is_some_and(|m| t - comecou >= m * 60 * S) {
                break 0;
            }
            for (fio, nome, ligada, k) in [(&mut cotacao, "a cotacao", CONEXAO.cotacao(), 2), (&mut ordens, "o servidor de ordens", CONEXAO.roteia(), 1)] {
                match fio.olhar(t, ligada) {
                    Some(None) => {
                        self.diz("CONEXAO_CAIU", format!("*** {nome} caiu *** code={}", CONEXAO.estados[k].load(Relaxed)));
                        if k == 1 {
                            let _ = entrada.send(Entrada::Fazer(Box::new(|n, _, _, _, _| n.servidor_caiu())));
                        }
                    }
                    Some(Some(fora)) => {
                        self.diz("RECONEXAO", format!("{nome} voltou depois de {:.1} s", fora as f64 / 1e9));
                        if k == 1 {
                            voltou();
                        }
                    }
                    None => {}
                }
            }
            // a corretora pode ter saido e voltado sem o servidor cair
            if corretoras != CONEXAO.corretoras.load(Relaxed) {
                corretoras = CONEXAO.corretoras.load(Relaxed);
                voltou();
            }
            if MUDOU.swap(false, Relaxed) || t >= prox_foto {
                prox_foto = t + S;
                let Some(f) = self.tirar(entrada) else {
                    self.diz("THREAD_CAIU", "*** a thread que decide nao respondeu em 5 s: o motor sobe de novo ***".into());
                    break SUBIR_DE_NOVO;
                };
                self.guardar(&f, &s, &vivo, entrada);
                PARADA.store(f.vista.parada(), Relaxed);
                if f.vista.sinais() != sinais {
                    sinais = f.vista.sinais();
                    self.diz("SINAIS", sinais.clone());
                }
                if let Some(x) = rajadas.conta(t, std::array::from_fn(|a| CONEXAO.negocios[a].load(Relaxed))) {
                    let e = &f.vista.espera;
                    self.diz("RAJADA", format!("{x}; a pior espera de quem decide, {:.1} ms as {}; {}", e.pior as f64 / 1e6, hms(e.pior_em / 1_000_000),
                                               dos_piores([NO_AVISO.tira(), NA_FILA.tira(), DECIDINDO.tira()])));
                    if let Some(x) = CONEXAO.entrega.linha() {
                        self.diz("ENTREGA", x);
                    }
                    let sao = [&CONEXAO.ofertas_perdidas, &CONEXAO.ofertas_sem_quem, &ofertas::PAGINAS_RUINS].map(|x| x.load(Relaxed));
                    for x in faltas.novas(sao) {
                        self.diz("LIVRO_DE_OFERTAS", x);
                    }
                }
                if t >= prox_minuto {
                    prox_minuto = t + 60 * S;
                    self.minuto(&f.vista, &trancar(&s.vista).clone(), &s.quem);
                }
                aj = f.vista.aj;
                AVISA_DE_FORA.store(aj.ordem_de_fora_aviso, Relaxed);
                OFERTAS_DE.store(aj.livro_de_ofertas, Relaxed);
                if aj.noticia_bloqueio_ligado && !com_agenda {
                    com_agenda = true;
                    self.agenda(dia, entrada);
                }
            }
            if t >= prox_vigia {
                prox_vigia = t + S / 2;
                if let Some(c) = self.vigiar(t, &aj, &mut congelada) {
                    break c;
                }
                if !aquecido {
                    aquecido = true;
                    self.aquecer(entrada);
                }
                // a historia chegou depois da subida (ou a base a corrigiu): vale se o pregao ainda nao comecou
                let em = mudou_em(&self.dado("historia.txt"));
                if em != preparo_em {
                    preparo_em = em;
                    let (p, notas) = (self.preparo(dia), self.notas.clone());
                    let _ = entrada.send(Entrada::Fazer(Box::new(move |n, _, t, _, _| {
                        // o preparo que falta serve a qualquer hora; o que ja' existe so' se corrige antes do pregao
                        let pode = p.pronto() && (!n.comecou() || !n.preparo().pronto());
                        if pode {
                            n.preparar(dia, p);
                        }
                        let obs = match pode {
                            true if n.comecou() => "o preparo novo vale; o sinal que conta as barras desde a abertura so' volta no proximo pregao",
                            true => "o preparo novo vale",
                            false => "fica o preparo que estava",
                        };
                        if N_SINAIS > 0 {
                            let _ = notas.send(Nota::Linha { t, ativo: None, ev: "PREPARO_DOS_SINAIS", obs: obs.into() });
                        }
                    })));
                }
            }
        };
        ACABOU.store(true, Relaxed);
        if let Some(f) = self.tirar(entrada) {
            self.guardar(&f, &s, &vivo, entrada);
        }
        self.guardar_o_resumo(entrada);
        if [SUBIR_DE_NOVO, TENTAR_DE_NOVO].contains(&codigo) && s.trocou {
            let _ = gravar(&self.o.pasta.join("conta_proxima.txt"), s.modo.nome()); // a subida nova fica na conta de agora
        }
        codigo
    }

    /// O preco de cada ativo: calado, ou chegando atrasado. So' avisa.
    fn precos(&self, t: Ns, precos: &mut [Preco; N_ATIVOS], prox: &mut Ns) {
        let diz = |a, ev, obs: Option<String>| {
            if let Some(obs) = obs {
                let _ = self.notas.send(Nota::Linha { t, ativo: Some(a), ev, obs });
            }
        };
        let quando = Ativo::TODOS.map(|a| CONEXAO.chegada[a as usize].quando());
        // as 18:00 o pregao ja' se esvazia; do BIT, o silencio e' comum
        let hora = (9 * 3600 + 300..17 * 3600 + 55 * 60).contains(&segundo_do_dia(t / 1_000_000));
        for a in [Ativo::Win, Ativo::Wdo] {
            let i = a as usize;
            let aberto = hora && quando[i] > 0 && !matches!(ESTADO_DO_ATIVO[i].load(Relaxed), 2 | 3 | 4 | 6 | 13);
            let outros = (0..N_ATIVOS).any(|k| k != i && t - quando[k] < S);
            diz(a, "COTACAO_PARADA", precos[i].calado(t, quando[i], aberto, outros));
        }
        if t >= *prox {
            *prox = t + S;
            for a in Ativo::TODOS {
                diz(a, "COTACAO_ATRASADA", precos[a as usize].velho(CONEXAO.chegada[a as usize].tira()));
            }
        }
    }

    /// Passa a' outra conta sem sair: a fita do dia e os sinais seguem. Nao ha' ordem viva, e nada abre ate' acabar.
    fn trocar(&self, s: &mut Sessao, modo: Modalidade, entrada: &Sender<Entrada>, vivo: &Path) {
        let (conta, corretora) = s.est.conta(modo);
        let dona = (conta.to_string(), corretora);
        let tem = s.la.dll().contas().contains(&dona);
        // Uma unica resposta. Quem pede reserva o espaco antes de entrar na fila de decisao.
        let (manda, chega) = sync_channel(1);
        // A leitura dos permanentes pode levar 2 s. Faz isso na ronda, nunca na thread que decide.
        let (mut novo, _) = zerado(modo, &self.o.dados, &self.notas);
        let _ = entrada.send(Entrada::Fazer(Box::new(move |n, c, t, _, _| {
            if !tem || !n.quieto(false) {
                n.depois = None;
                let _ = manda.try_send(None);
                return;
            }
            let foto = Instantaneo { vista: Vista::de(n, t), estado: Estado::de(n, c, t), permanentes: None };
            // daqui em diante nada pode sair: a posicao que fica na conta de antes nao e' mais deste nucleo
            novo.mercado_de(n);
            novo.depois = n.depois.take();
            *n = novo;
            let _ = manda.try_send(Some(foto));
        })));
        let Ok(Some(foto)) = chega.recv_timeout(Duration::from_secs(5)) else {
            self.diz("TROCA_RECUSADA", format!("NAO trocou para {conta}@{corretora}: {}", if tem { "ha' ordem viva" } else { "a DLL nao mostra essa conta" }));
            return;
        };
        self.guardar(&foto, s, vivo, entrada);
        let de = s.quem.conta.clone();
        s.la.trocar(conta, corretora);
        s.arq_estado = self.dado(&format!("estado_{conta}_{corretora}.json"));
        let guardado = ler_json(&s.arq_estado);
        let (ja, sobras) = self.ordens_de_antes(&s.la, &guardado, s.dia);
        let _ = s.avisos.send(Aviso::Conta(dona.clone(), ja));
        let (tem, vivas) = self.o_que_ha(&s.la, &guardado, &s.quem.tickers, s.dia, &sobras);
        let mapa = self.mapa.clone();
        let (feito, espera) = channel();
        let so_olhar = self.o.so_olhar;
        let (mut novo, mut cn) = zerado(modo, &self.o.dados, &self.notas);
        let _ = entrada.send(Entrada::Fazer(Box::new(move |n, c, t, out, fatos| {
            novo.mercado_de(n);
            herdar(&mut novo, &mapa, t, &vivas);
            retomar(&mut novo, &mut cn, &guardado, t, tem, out, fatos);
            cn.sinais_de(&mut novo, c);
            if so_olhar {
                novo.ligado = [false; N_DONOS];
            }
            (*n, *c) = (novo, cn);
            let _ = feito.send(());
        })));
        let ok = espera.recv_timeout(Duration::from_secs(5)).is_ok();
        (s.modo, s.trocou) = (modo, true);
        (s.quem.conta, s.quem.real) = (format!("{conta}@{corretora}"), modo.dinheiro());
        self.anunciar(modo, &dona);
        self.diz("TROCA_DE_CONTA", format!("de {de} para {} ({}){}", s.quem.conta, modo.nome(), if ok { "" } else { " *** quem decide nao respondeu ***" }));
    }

    /// A agenda economica de hoje, para o bloqueio por noticia; sem ela o ajuste nao segura nada, e isso se diz.
    fn agenda(&self, dia: i64, entrada: &Sender<Entrada>) {
        let d = aaaammdd(dia);
        let arq = PathBuf::from(format!(r"C:\rtrader\mercado\calendario_economico\cal_{:04}-{:02}-{:02}.json", d / 10_000, d / 100 % 100, d % 100));
        let v = agenda(&ler_json(&arq));
        self.diz("AGENDA", if v.is_empty() { format!("*** sem a agenda de hoje ({}): o bloqueio por noticia nao segura nada ***", arq.display()) }
                           else { format!("{} eventos de hoje; o bloqueio por noticia vale", v.len()) });
        let _ = entrada.send(Entrada::Fazer(Box::new(move |n, _, _, _, _| n.noticias = v)));
    }

    fn guardar(&self, f: &Instantaneo, s: &Sessao, vivo: &Path, entrada: &Sender<Entrada>) {
        let conta = trancar(&s.vista).clone();
        let locais = locais_da_foto(&f.vista, &self.mapa);
        let id = |r| locais.iter().find(|(chave, _)| *chave == r).and_then(|x| x.1);
        let mut nossas = Vec::with_capacity(locais.len());
        for a in Ativo::TODOS {
            let mesa = &f.vista.mesas[a as usize];
            for p in &mesa.pernas {
                let local = id(p.r);
                let nome = conta.vivas.iter().find(|x| Some(x.0.local) == local).map_or("", |x| &x.0.nome);
                nossas.push(anota(local, nome, a, p));
            }
        }
        let r = retrato(&f.vista, &s.quem, &conta, id);
        let mut e = f.estado.json();
        if let J::Obj(v) = &mut e {
            v.push(("nossas".into(), nossas.into()));
        }
        let grava = |p: &Path, texto: &str| {
            if let Err(e) = gravar(p, texto) {
                self.diz("NAO_GRAVOU", format!("{}: {e}", p.display()));
            }
        };
        // de um dia para o outro o motor nao fica no ar: o estado de hoje e' o do dia da subida
        if hoje() == s.dia {
            grava(&s.arq_estado, &e.to_string());
        }
        grava(vivo, &r.to_string());
        if let Some(p) = &f.permanentes {
            let arq = self.dado("permanentes.txt");
            if let Err(e) = salvar_permanentes(&arq, p, entrada) {
                self.diz("NAO_GRAVOU", format!("{}: {e}; tenta de novo no proximo retrato", arq.display()));
            }
        }
    }

    /// Uma linha por minuto: o resultado que a corretora mostra de cada ativo, sem as taxas.
    fn minuto(&self, v: &Vista, c: &DaConta, quem: &Quem) {
        let (mut contratos, mut total) = ([0; N_ATIVOS], 0.0);
        for a in Ativo::TODOS {
            let Some(p) = c.ativos[a as usize] else { continue };
            let k = a.reais_por_ponto();
            let realizado = (p.vendas.0 as f64 * p.vendas.1 - p.compras.0 as f64 * p.compras.1 + p.posicao as f64 * p.medio) * k;
            let aberto = if p.posicao != 0 { (v.mesas[a as usize].ultimo - p.medio) * p.posicao as f64 * k } else { 0.0 };
            self.diz(["RESULTADO_DIA_RAW_WIN", "RESULTADO_DIA_RAW_WDO", "RESULTADO_DIA_RAW_BIT"][a as usize],
                     format!("ticker={} realizado={realizado:+.2} nao_realizado={aberto:+.2} pos={} mudou=False total={:+.2}", quem.tickers[a as usize],
                             p.posicao, realizado + aberto));
            contratos[a as usize] = p.compras.0 + p.vendas.0;
            total += realizado + aberto;
        }
        if c.ativos.iter().any(Option::is_some) {
            self.diz("DESPESAS_DO_DIA", despesas(&v.aj.custo, contratos, total));
            self.diz("LIMITES_DO_DIA", limites(&v.aj, v.nivel_perda, &v.zeragem));
        }
    }

    /// Alguma coisa que so' uma subida nova resolve? `disse` = quando a linha da DLL congelada saiu pela ultima vez.
    fn vigiar(&self, t: Ns, aj: &crate::ajustes::Ajustes, disse: &mut Ns) -> Option<i32> {
        let desde = ENVIANDO.load(Relaxed);
        if let Some(oque) = preso(t, desde, OUVINDO.load(Relaxed)) {
            self.diz("ENVIO_PRESO", format!("*** a DLL nao devolve {oque}: o motor sobe de novo ***"));
            return Some(SUBIR_DE_NOVO);
        }
        let log = mudou_em(&log_da_dll(t)).unwrap_or(0);
        if !congelou(aj, t, CONEXAO.ultimo.load(Relaxed), log) {
            return None;
        }
        let arq = self.dado("vigia.json");
        let foram: Vec<Ns> = ler_json(&arq).get("relancou").lista().iter().filter_map(J::int).map(|s| s * S).collect();
        if !relancar(aj, t, &foram) {
            if let Some(porque) = por_que_nao_sobe(aj, t, disse) {
                self.diz("DLL_CONGELADA", format!("*** nenhum aviso e o log dela parado ha' {} s, e {porque}: o motor esta' cego e NAO sobe de novo; \
                                                   so' as ordens que ja' estao na bolsa protegem a posicao ***", aj.vigia_dll_limite_s));
            }
            return None;
        }
        self.diz("DLL_CONGELADA", format!("*** nenhum aviso e o log dela parado ha' {} s: o motor sobe de novo ***", aj.vigia_dll_limite_s));
        self.anotar_vigia("relancou", foram.iter().chain([&t]).map(|x| J::from(x / S)).collect::<Vec<_>>().into());
        Some(SUBIR_DE_NOVO)
    }

    fn anotar_vigia(&self, chave: &str, valor: J) {
        let arq = self.dado("vigia.json");
        let mut v = if let J::Obj(v) = ler_json(&arq) { v } else { vec![] };
        v.retain(|x| x.0 != chave);
        v.push((chave.into(), valor));
        let _ = gravar(&arq, &J::Obj(v).to_string());
    }

    /// O pregao de hoje entra na historia dos sinais, se foi visto inteiro.
    fn guardar_o_resumo(&self, entrada: &Sender<Entrada>) {
        if segundo_do_dia(agora() / 1_000_000) < 18 * 3600 + 31 * 60 {
            return;
        }
        let (manda, chega) = channel::<Option<(i64, Resumo)>>();
        let _ = entrada.send(Entrada::Fazer(Box::new(move |n, _, _, _, _| {
            let _ = manda.send(n.resumo().map(|r| (n.dia(), r)));
        })));
        if let Ok(Some((dia, r))) = chega.recv_timeout(Duration::from_secs(5)) {
            let arq = self.dado("historia.txt");
            let mut h = Historia::ler(&arq);
            h.por(dia, r);
            let ok = h.gravar(&arq);
            self.diz("HISTORIA", format!("o pregao {} entrou na historia dos sinais: {ok:?}", aaaammdd(dia)));
        }
    }
}

/// O nucleo de uma conta como ele nasce: os ajustes da modalidade e os permanentes. Sem conseguir ler os permanentes, nenhum
/// sinal liga: um deles pode ser o que o operador desligou.
fn zerado(modo: Modalidade, dados: &Path, notas: &Sender<Nota>) -> (Nucleo, Comandos) {
    let mut n = Nucleo::novo(modo.ajustes());
    if modo == Modalidade::Swing {
        n.zeragem = [None; N_ATIVOS]; // a swing carrega de um pregao para o outro
    }
    let (arq, mut porque) = (dados.join("permanentes.txt"), "nao e' um texto comum".to_string());
    // quem o estiver gravando ou conferindo solta logo
    let lido = ate(Duration::from_secs(2), || match std::fs::read(&arq) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            porque = e.to_string();
            None
        }
        r => Some(r.unwrap_or_default()),
    });
    let texto = lido.filter(|b| !b.contains(&0)).map(|b| String::from_utf8_lossy(&b).trim_start_matches('\u{feff}').to_string());
    if texto.is_none() {
        let sinais = if N_SINAIS > 0 { " Todos os sinais ficam desligados." } else { "" };
        let obs = format!("*** nao li {}: {porque}.{sinais} Feche o programa que segura o arquivo, confira o que ha' nele \
                           e suba o motor de novo antes de mudar qualquer permanente ***", arq.display());
        let _ = notas.send(Nota::Linha { t: agora(), ativo: None, ev: "PERMANENTES_NAO_LIDOS", obs });
    }
    let texto = texto.unwrap_or_else(|| Dono::SINAIS.map(|d| format!("sinal_ligado|{}=0\n", d.nome())).concat());
    let (mut c, ruins) = Comandos::novo(&mut n, &texto, modo.dinheiro());
    c.modo = modo;
    for r in ruins {
        let _ = notas.send(Nota::Linha { t: agora(), ativo: None, ev: "PERMANENTE_RECUSADO", obs: r });
    }
    (n, c)
}

/// A marca so' cai quando o disco confirmou exatamente a versao ainda em uso.
fn salvar_permanentes(arq: &Path, texto: &str, entrada: &Sender<Entrada>) -> std::io::Result<()> {
    gravar(arq, texto)?;
    let salvo = texto.to_owned();
    let _ = entrada.send(Entrada::Fazer(Box::new(move |_, c, _, _, _| {
        if c.gravar && c.permanentes() == salvo {
            c.gravar = false;
        }
    })));
    Ok(())
}

/// O envio usa este mesmo mapa. Sob a trava, so' as consultas de id, nunca o JSON nem a busca de nomes.
fn locais_da_foto(v: &Vista, mapa: &Mutex<Mapa>) -> Vec<(Ref, Option<i64>)> {
    let mut ids: Vec<_> = v.mesas.iter().flat_map(|m| &m.pernas).map(|p| (p.r, None)).collect();
    if !ids.is_empty() {
        let m = trancar(mapa);
        for (r, local) in &mut ids {
            *local = m.local(*r);
        }
    }
    ids
}

/// Uma ordem nossa como fica no estado gravado, para a subida seguinte a reconhecer. O numero local muda a cada sessao; o `nome` na
/// bolsa, nao (vazio nos primeiros segundos de vida dela).
fn anota(local: Option<i64>, nome: &str, a: Ativo, p: &Perna) -> J {
    obj! {"local" => local, "nome" => nome, "ativo" => a.nome(), "lado" => p.lado.sinal(), "qtd" => p.qtd, "preco" => p.preco,
          "disparo" => p.disparo, "papel" => p.papel.nome()}
}

/// O papel da ordem gravada `j`, com esta posicao no ativo. A 1.2.0 nao o gravava: sai dos precos e do lado.
fn papel_de(j: &J, posicao: i64) -> Papel {
    let (nome, n) = (j.get("papel").texto(), |k: &str| j.get(k).num().unwrap_or(0.0));
    let dito = [Papel::Entrada, Papel::Dobra, Papel::Stop, Papel::Alvo, Papel::Reducao, Papel::Saida].into_iter().find(|p| p.nome() == nome);
    dito.unwrap_or(match (n("disparo") > 0.0, n("lado") * (posicao as f64) < 0.0, n("preco") > 0.0) {
        (true, ..) => Papel::Stop,
        (_, true, true) => Papel::Alvo,
        (_, true, false) => Papel::Saida,
        _ => Papel::Entrada,
    })
}

/// Uma ordem do motor que segue viva depois do prazo do cancelamento: o numero local, o papel e de quem era a posicao.
type Sobra = (i64, Papel, Option<Dono>);

/// As sobras ainda vivas, como estao agora.
fn herdadas(sobras: &[Sobra], ordem: impl Fn(i64) -> Option<Ficha>) -> Vec<(i64, Herdada)> {
    sobras.iter().filter_map(|&(local, papel, dono)| {
        let f = ordem(local).filter(|f| estado(f.estado) == Some(EstadoOrdem::Viva))?;
        Some((local, Herdada { ativo: f.ativo?, papel, lado: Lado::de(f.lado), qtd: f.qtd, preco: f.preco.max(0.0), disparo: f.disparo.max(0.0),
                               executada: f.executada, medio: f.medio, dono }))
    }).collect()
}

/// Cada uma entra na mesa e no mapa: os avisos dela chegam ao motor, e a recusa do cancelamento tambem.
fn herdar(n: &mut Nucleo, mapa: &Mutex<Mapa>, t: Ns, vivas: &[(i64, Herdada)]) {
    for (local, h) in vivas {
        let r = n.herdar(t, h);
        let mut m = trancar(mapa);
        m.por(r, *local);
        m.registrar(r, DoMapa::Cancelar);
    }
}

/// Em que ativos havia posicao, ou uma entrada a caminho, quando o motor caiu.
fn tinha_posicao(guardado: &J, hoje: i64) -> [bool; N_ATIVOS] {
    let mesas = if guardado.get("dia").int() == Some(hoje) { guardado.get("mesas").lista() } else { &[] };
    Ativo::TODOS.map(|a| mesas.iter().any(|m| m.get("ativo").texto() == a.nome() && ["posicao", "abrindo"].iter().any(|k| m.get(k).int().unwrap_or(0) != 0)))
}

/// Ja' se sabe a posicao, `ha` tanto tempo perguntando? "Sem posicao" tambem e' o que a DLL diz antes de saber: espera-se por cada ativo
/// que tinha uma, ate' 7 s; sem nenhum, 2 s.
fn sabe_a_posicao(havia: [bool; N_ATIVOS], la: [Option<i64>; N_ATIVOS], ha: Duration) -> bool {
    let algum = havia.contains(&true);
    let todas = if algum { havia.iter().zip(&la).all(|(h, q)| !h || *q != Some(0)) } else { la.iter().any(|q| q.is_some_and(|q| q != 0)) };
    la.iter().all(Option::is_some) && (todas || ha > Duration::from_secs(if algum { 7 } else { 2 }))
}

/// Esta ordem, viva na subida, e' uma das que o motor deixou? Com os dois nomes, eles dizem; sem um deles, o que ela pede.
fn qual_nossa<'a>(nossas: &'a [J], f: &Ficha) -> Option<&'a J> {
    nossas.iter().find(|j| {
        let (n, nome) = (|k: &str| j.get(k).num().unwrap_or(0.0), j.get("nome").texto());
        if !nome.is_empty() && !f.nome.is_empty() {
            return nome == f.nome;
        }
        f.ativo.is_some_and(|a| a.nome() == j.get("ativo").texto()) && n("lado") == f.lado as f64 && n("qtd") == (f.qtd - f.executada) as f64
            && n("preco") == f.preco.max(0.0) && n("disparo") == f.disparo.max(0.0)
    })
}

/// Quanto a subida espera pelo servidor de ordens. Sem ele a conta aparece zerada: com posicao ou ordem de hoje no estado, subir assim as
/// daria por fechadas, e na volta dele a posicao seria adotada como do operador, sem protecao.
fn espera_o_servidor(guardado: &J, hoje: i64) -> Duration {
    let deixou = guardado.get("dia").int() == Some(hoje)
        && (!guardado.get("nossas").lista().is_empty() || guardado.get("mesas").lista().iter().any(|m| m.get("posicao").int().unwrap_or(0) != 0));
    Duration::from_secs(if deixou { 600 } else { 30 })
}

/// O estado mudou: a ronda grava ja', sem esperar o segundo.
static MUDOU: AtomicBool = AtomicBool::new(false);
static ACABOU: AtomicBool = AtomicBool::new(false);
/// As voltas de quem sobe e vigia: paradas, ele esta' preso numa chamada.
static VOLTAS: AtomicU64 = AtomicU64::new(0);
/// De quantos o operador quer o livro ordem a ordem (`livro_de_ofertas`), para a thread que o grava.
static OFERTAS_DE: AtomicI64 = AtomicI64::new(0);
/// A conta sem posicao e sem ordem, no ultimo retrato: so' assim se pede de novo o livro inteiro, que ocupa a DLL.
static PARADA: AtomicBool = AtomicBool::new(false);

/// O nome de um arquivo de livro: quando nasceu, e do que ele e'.
fn nome_do_livro(t: Ns, de: &str) -> String {
    let s = segundo_do_dia(t / 1_000_000);
    format!("{}_{:06}_{de}.livro", aaaammdd(dia_de(t / 1_000_000)), s / 3600 * 10_000 + s / 60 % 60 * 100 + s % 60)
}

/// O log do dia da DLL, na pasta em que o processo roda.
fn log_da_dll(t: Ns) -> PathBuf {
    let d = aaaammdd(dia_de(t / 1_000_000));
    PathBuf::from(format!("Logs/LogDesktop_{:04}_{:02}_{:02}.log", d / 10_000, d / 100 % 100, d % 100))
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn o_livro_que_nao_grava_tenta_de_novo_e_nunca_derruba() {
        let (acabou, mut vezes, mut erros) = (AtomicBool::new(false), 0, 0);
        insistir(Duration::from_millis(5), &acabou, || {
            vezes += 1;
            if vezes < 4 {
                return Err(std::io::Error::other("disco cheio"));
            }
            acabou.store(true, Relaxed); // gravou ate' o fim do dia
            Ok(())
        }, |_| erros += 1);
        assert_eq!((vezes, erros), (4, 3));
        // e a hora de acabar nao espera o minuto da nova tentativa
        let (t, acabou) = (Instant::now(), AtomicBool::new(true));
        insistir(Duration::from_secs(60), &acabou, || Err(std::io::Error::other("x")), |_| {});
        assert!(t.elapsed() < Duration::from_secs(1));
        let morta = || {
            let j = thread::spawn(|| {});
            while !j.is_finished() {
                thread::yield_now();
            }
            j
        };
        assert_eq!(caiu(&[("livros", morta()), ("ofertas", morta())]), None, "o livro e' so' registro");
        assert_eq!(caiu(&[("livros", morta()), ("envia", morta())]), Some("envia"));
        // mas quem parou de gravar se diz, uma vez cada
        let (t, mut ditas) = ([("envia", morta()), ("livros", morta()), ("ofertas", morta())], vec![]);
        assert_eq!((parou_de_gravar(&t, &mut ditas), parou_de_gravar(&t, &mut ditas), parou_de_gravar(&t, &mut ditas)), (Some("livros"), Some("ofertas"), None));
        // a noite acha o dia e os contratos pelo nome
        assert_eq!(nome_do_livro(1_797_426_000_019 * 1_000_000, "WING27_WDOF27"), "20261216_100000_WING27_WDOF27.livro");
    }

    #[test]
    fn o_pedido_so_e_atendido_depois_que_o_estado_voltou() {
        struct Falso(Sender<&'static str>);
        impl DaAgenda for Falso {
            fn atender(&mut self, _: J) -> J {
                let _ = self.0.send("atendeu");
                J::Nulo
            }
            fn ativos(&mut self) -> Option<[(i64, bool); N_ATIVOS]> {
                None
            }
            fn retrato(&mut self) -> J {
                J::Nulo
            }
            fn diz(&mut self, ev: &'static str, _: String) {
                let _ = self.0.send(ev);
            }
        }
        let raiz = std::env::temp_dir().join(format!("rtrader_voltou_{}", std::process::id()));
        std::fs::create_dir_all(&raiz).unwrap();
        let pede = |ha: u64| {
            let f = raiz.join("pedido");
            std::fs::write(&f, r#"{"id": "1", "comandos": [{"acao": "fechar"}]}"#).unwrap();
            std::fs::File::options().write(true).open(&f).unwrap().set_modified(std::time::SystemTime::now() - Duration::from_secs(ha)).unwrap();
            std::fs::rename(f, raiz.join("robo_multi_comando.json")).unwrap();
        };
        pede(0);
        let ((voltou, espera), (manda, chega)) = (channel(), channel());
        let (pasta, agenda) = (Pasta::nova(&raiz), Agenda::nova(&raiz));
        thread::spawn(move || pedidos(espera, pasta, agenda, Falso(manda)));
        assert!(chega.recv_timeout(Duration::from_millis(300)).is_err(), "atendeu com o motor ainda vazio");
        voltou.send(()).unwrap();
        assert_eq!(chega.recv_timeout(Duration::from_secs(5)), Ok("atendeu"), "o pedido feito durante a subida nao se perde");
        pede(61);
        assert_eq!(chega.recv_timeout(Duration::from_secs(5)), Ok("COMANDO_MCP_VELHO"), "o que passou da hora fica no registro");
        std::fs::remove_dir_all(&raiz).unwrap();
    }

    #[test]
    fn quem_espera_a_subida_da_voltas() {
        let antes = VOLTAS.load(Relaxed);
        assert!(ate(Duration::from_millis(100), || None::<()>).is_none());
        assert!(VOLTAS.load(Relaxed) >= antes + 3, "a espera pareceria uma chamada presa");
    }

    #[test]
    fn o_permanentes_que_nao_se_le_deixa_os_sinais_desligados_e_diz() {
        let d = std::env::temp_dir().join(format!("rtrader_permanentes_{}", std::process::id()));
        let arq = d.join("permanentes.txt");
        let sobe = || {
            let (notas, linhas) = channel();
            let (n, c) = zerado(Modalidade::Real, &d, &notas);
            drop(notas);
            (Dono::SINAIS.map(|s| n.ligado[s as usize]), linhas.iter().count(), c.permanentes())
        };
        let (ligados, desligados) = ([true; N_SINAIS], [false; N_SINAIS]);
        let desliga = format!("sinal_ligado|{}=0", Dono::SINAIS[0].nome());
        // uma pasta no lugar dele: existe, e nao se le
        std::fs::create_dir_all(&arq).unwrap();
        let (l, linhas, grava) = sobe();
        assert_eq!((l, linhas), (desligados, 1), "um deles pode ser o que o operador desligou");
        assert!(grava.contains(&desliga), "o proximo permanente que ele mudar nao pode religar o sinal: {grava}");
        std::fs::remove_dir(&arq).unwrap();
        assert_eq!(sobe(), (ligados, 0, String::new()), "sem o arquivo nao ha' nada a aplicar");
        let so_o_1o = std::array::from_fn(|k| k != 0);
        for antes in [&b"# n\xE3o mexer\r\n"[..], b"\xEF\xBB\xBF"] {
            std::fs::write(&arq, [antes, desliga.as_bytes()].concat()).unwrap();
            assert_eq!(sobe(), (so_o_1o, 0, format!("{desliga}\n")), "um acento em ANSI, ou a marca do UTF-8 na frente");
        }
        // o UTF-16 que o PowerShell as vezes grava
        std::fs::write(&arq, desliga.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<u8>>()).unwrap();
        assert_eq!(sobe().0, desligados);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_senha_recusada_diz_o_motivo_e_nao_se_repete() {
        let ms = Duration::from_millis;
        let sobe = |ve: &dyn Fn() -> (bool, i32, i32)| match espera_a_cotacao(ms(400), ms(100), ve) {
            Ok(()) => "subiu".to_string(),
            Err(DeNovo(_)) => "de novo".into(),
            Err(Nao(porque)) => porque,
        };
        for (login, ativacao, diz) in [(1, -1, "o usuario"), (2, -1, "a senha"), (3, -1, "bloqueada"), (4, -1, "vencida"), (0, 1, "a licenca")] {
            let porque = sobe(&|| (false, login, ativacao));
            assert!(porque.contains(diz), "login {login}, ativacao {ativacao}: {porque}");
        }
        for (login, ativacao) in [(-1, -1), (0, 0), (200, -1)] {
            assert_eq!(sobe(&|| (false, login, ativacao)), "de novo", "login {login}");
        }
        // uma recusa que passa, e a que chega com a cotacao ja' conectada
        let t = Instant::now();
        assert_eq!(sobe(&|| (t.elapsed() > ms(200), if t.elapsed() < ms(50) { 2 } else { 0 }, 0)), "subiu");
        assert_eq!(sobe(&|| (true, 2, 0)), "subiu");
    }

    #[test]
    fn a_ronda_recebe_vista_e_estado_do_mesmo_evento() {
        let (tx, rx) = channel();
        let decide = thread::spawn(move || {
            let mut n = Nucleo::novo(Modalidade::Simulador.ajustes());
            let mut c = Comandos::novo(&mut n, "", false).0;
            for i in 1..=3 {
                n.mesas[0].posicao = i;
                c.gravar = i == 2;
                let Entrada::Fazer(f) = rx.recv_timeout(Duration::from_secs(2)).unwrap() else { panic!() };
                f(&mut n, &mut c, i * S, &mut vec![], &mut vec![]);
            }
        });
        let o = Opcoes { modalidade: Modalidade::Simulador, so_olhar: true, minutos: None, anterior: None,
                         pasta: PathBuf::new(), dados: PathBuf::new(), ate: 0 };
        let v = Vivo { o, notas: channel().0, mapa: Arc::new(Mutex::new(Mapa::default())), dll: None, threads: vec![] };
        let fotos: Vec<_> = (0..3).map(|_| v.tirar(&tx).unwrap()).collect();
        decide.join().unwrap();
        for (i, f) in (1..=3).zip(fotos) {
            assert_eq!((f.vista.t, f.vista.mesas[0].posicao), (i * S, i));
            assert_eq!(f.estado.json().get("mesas").lista()[0].get("posicao").int(), Some(i));
            assert_eq!(f.permanentes.is_some(), i == 2);
        }
        assert!(v.tirar(&tx).is_none());
    }

    #[test]
    fn revisao_permanentes_so_confirmam_a_versao_gravada() {
        let d = std::env::temp_dir().join(format!("rtrader_confirma_{}", std::process::id()));
        let arq = d.join("permanentes.txt");
        let (tx, rx) = channel();
        let mut n = Nucleo::novo(Modalidade::Simulador.ajustes());
        let desliga = format!("sinal_ligado|{}=0", Dono::SINAIS[0].nome());
        let (mut c, erros) = Comandos::novo(&mut n, &desliga, false);
        assert!(erros.is_empty());
        c.gravar = true;
        let p = c.permanentes();
        assert!(salvar_permanentes(&arq, &p, &tx).is_err());
        assert!(c.gravar && rx.try_recv().is_err());
        std::fs::create_dir_all(&d).unwrap();
        for (texto, pendente) in [("", true), (p.as_str(), false)] {
            salvar_permanentes(&arq, texto, &tx).unwrap();
            let Entrada::Fazer(f) = rx.try_recv().unwrap() else { panic!() };
            f(&mut n, &mut c, 0, &mut vec![], &mut vec![]);
            assert_eq!(c.gravar, pendente);
        }
        assert_eq!(std::fs::read_to_string(&arq).unwrap(), p);
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn revisao_ids_do_retrato_sao_consistentes() {
        let mapa = Mutex::new(Mapa::default());
        let mut v = Vista::de(&Nucleo::novo(Modalidade::Simulador.ajustes()), agora());
        let perna = |r| Perna { r, papel: Papel::Stop, lado: Lado::Venda, qtd: 1, preco: 100.0, disparo: 105.0 };
        v.mesas[0].pernas = vec![perna(1), perna(2)];
        v.mesas[2].pernas.push(perna(3));
        trancar(&mapa).por(1, 500);
        trancar(&mapa).por(3, 502);
        let ids = locais_da_foto(&v, &mapa);
        mapa.try_lock().unwrap().por(2, 501);
        assert_eq!(ids, [(1, Some(500)), (2, None), (3, Some(502))]);
        assert_eq!(locais_da_foto(&v, &mapa)[1].1, Some(501));
    }

    #[test]
    fn a_ordem_que_o_motor_deixou_se_reconhece_na_subida_seguinte() {
        let perna = |lado, disparo| Perna { r: 1, papel: Papel::Stop, lado, qtd: 1, preco: 165_810.0, disparo };
        let ficha = |nome: &str, lado, preco, disparo| Ficha { local: 900, nome: nome.into(), ativo: Some(Ativo::Win), lado, qtd: 1, preco,
                                                               disparo, ..Default::default() };
        // o que uma sessao grava, como a outra le do disco
        let gravada = |nome: &str, p: Perna| J::from(vec![J::ler(&anota(Some(7), nome, Ativo::Win, &p).to_string()).unwrap()]);
        for (lado, s) in [(Lado::Compra, 1), (Lado::Venda, -1)] {
            let stop = gravada("B7", perna(lado, 165_910.0));
            let e = |f: &Ficha| qual_nossa(stop.lista(), f).is_some();
            assert!(e(&ficha("B7", s, 165_810.0, 165_910.0)), "a perna de {lado:?} e' do motor");
            assert!(e(&ficha("B7", s, 166_000.0, 166_100.0)), "o preco mudou no caminho: o nome na bolsa diz que e' ela");
            assert!(!e(&ficha("C9", s, 165_810.0, 165_910.0)), "outra ordem com os mesmos precos");
            // sem o nome (ela acabou de nascer) valem o ativo, o lado, a quantidade e os precos; a limite vem com disparo -1
            let alvo = gravada("", perna(lado, 0.0));
            let e = |f: &Ficha| qual_nossa(alvo.lista(), f).is_some();
            assert!(e(&ficha("B8", s, 165_810.0, -1.0)), "o alvo de {lado:?} e' do motor");
            assert!(!e(&ficha("B8", -s, 165_810.0, -1.0)) && !e(&ficha("B8", s, 165_815.0, -1.0)));
            // o numero local e' de cada sessao: nesta, o 7 pode ser uma ordem do operador
            assert!(!e(&Ficha { local: 7, ..ficha("D1", -s, 170_000.0, -1.0) }), "o local de outra sessao nao diz nada");
        }
    }

    #[test]
    fn a_subida_espera_cada_ativo_que_tinha_posicao() {
        let g = J::ler(r#"{"dia": 9, "mesas": [{"ativo": "WIN", "posicao": 1}, {"ativo": "WDO", "posicao": 0, "abrindo": -1}, {"ativo": "BIT", "posicao": 0}]}"#).unwrap();
        assert_eq!((tinha_posicao(&g, 9), tinha_posicao(&g, 10)), ([true, true, false], [false; 3]));
        let s = Duration::from_secs;
        let sabe = |havia, la: [i64; 3], ha| sabe_a_posicao(havia, la.map(Some), ha);
        // o WIN apareceu e o WDO, que tambem tinha, ainda nao
        assert!(!sabe([true, true, false], [1, 0, 0], s(3)) && sabe([true, true, false], [1, -1, 0], s(0)));
        assert!(!sabe([false, true, false], [1, 0, 0], s(3)), "outro ativo com posicao nao responde por ele");
        // passou o tempo: ela pode ter fechado com o motor fora
        assert!(!sabe([true, true, false], [1, 0, 0], s(7)) && sabe([true, true, false], [1, 0, 0], Duration::from_millis(7_001)));
        // com um ativo so', e sem nenhum, como sempre foi
        assert!(sabe([true, false, false], [1, 0, 0], s(0)) && !sabe([true, false, false], [0, 0, 0], s(3)));
        assert!(!sabe([false; 3], [0; 3], s(2)) && sabe([false; 3], [0; 3], Duration::from_millis(2_001)) && sabe([false; 3], [0, 3, 0], s(0)));
        // sem resposta de um ativo, nunca
        assert!(!sabe_a_posicao([false; 3], [Some(0), None, Some(0)], s(8)));
    }

    #[test]
    fn a_ordem_de_antes_que_segue_viva_volta_com_o_papel_dela() {
        let perna = |papel, lado, preco, disparo| Perna { r: 1, papel, lado, qtd: 2, preco, disparo };
        let grava = |p: Perna| J::ler(&anota(Some(7), "B7", Ativo::Win, &p).to_string()).unwrap();
        for papel in [Papel::Entrada, Papel::Dobra, Papel::Stop, Papel::Alvo, Papel::Reducao, Papel::Saida] {
            assert_eq!(papel_de(&grava(perna(papel, Lado::Venda, 100.0, 0.0)), 1), papel);
        }
        // o que a versao de antes gravou nao diz o papel: sai dos precos e da posicao
        let velha = |lado: i64, preco: f64, disparo: f64, posicao| papel_de(&obj! {"lado" => lado, "preco" => preco, "disparo" => disparo}, posicao);
        assert_eq!(velha(-1, 90.0, 95.0, 1), Papel::Stop);
        assert_eq!((velha(-1, 110.0, 0.0, 1), velha(1, 110.0, 0.0, -1)), (Papel::Alvo, Papel::Alvo));
        assert_eq!((velha(1, 90.0, 0.0, 1), velha(1, 90.0, 0.0, 0)), (Papel::Entrada, Papel::Entrada));
        assert_eq!(velha(-1, 0.0, 0.0, 1), Papel::Saida);
        // so' as que ainda estao vivas, com o que ja' executaram
        let ficha = |local, estado, executada| Ficha { local, estado, executada, medio: 95.0, ativo: Some(Ativo::Win), lado: -1, qtd: 3, preco: 90.0,
                                                       disparo: 95.0, ..Default::default() };
        let la = [ficha(1, 0, 1), ficha(2, 4, 0)];
        let v = herdadas(&[(1, Papel::Stop, Some(Dono::Manual)), (2, Papel::Alvo, None), (3, Papel::Alvo, None)], |l| la.iter().find(|f| f.local == l).cloned());
        assert_eq!(v.len(), 1);
        let (local, h) = &v[0];
        assert_eq!((*local, h.papel, h.lado, h.qtd, h.executada, h.medio, h.disparo), (1, Papel::Stop, Lado::Venda, 3, 1, 95.0, 95.0));
    }

    #[test]
    fn com_posicao_ou_ordem_no_estado_a_subida_espera_mais_pelo_servidor_de_ordens() {
        let espera = |s: &str| espera_o_servidor(&J::ler(s).unwrap(), 20_000).as_secs();
        assert_eq!(espera(r#"{"dia": 20000, "mesas": [{"ativo": "WIN", "posicao": 0}, {"ativo": "WDO", "posicao": -1}], "nossas": []}"#), 600);
        assert_eq!(espera(r#"{"dia": 20000, "mesas": [{"ativo": "WIN", "posicao": 0}], "nossas": [{"ativo": "WIN"}]}"#), 600);
        assert_eq!(espera(r#"{"dia": 20000, "mesas": [{"ativo": "WIN", "posicao": 0}], "nossas": []}"#), 30, "nao ha' o que perder");
        assert_eq!(espera(r#"{"dia": 19999, "mesas": [{"ativo": "WIN", "posicao": 1}], "nossas": []}"#), 30, "o estado e' de outro dia");
        assert_eq!(espera("null"), 30);
    }

    #[test]
    fn o_que_falta_na_gravacao_se_diz_com_quantos() {
        let mut f = Faltas::default();
        assert!(f.novas([0, 0, 0]).is_empty());
        let v = f.novas([3, 0, 1]);
        assert!(v.len() == 2 && v[0].contains("3 avisos nao couberam") && v[1].contains("1 paginas"), "{v:?}");
        assert!(f.novas([3, 0, 1]).is_empty(), "uma vez");
        let v = f.novas([5, 40, 1]);
        assert!(v.len() == 2 && v[0].contains("2 avisos nao couberam") && v[1].contains("40 avisos nao acharam quem"), "{v:?}");
    }

    #[test]
    fn a_forca_so_depois_da_hora() {
        let h = 20 * 3600;
        assert!(!passou_da_hora(h + 59, h, 40_000, None));
        assert!(passou_da_hora(h + 60, h, 40_000, None));
        assert!(!passou_da_hora(9 * 3600, h, 600, None));
        assert!(!passou_da_hora(h + 3600, h, 30, None), "quem sobe depois da hora acaba sozinho");
        assert!(!passou_da_hora(h + 3600, h, 179, Some(1)) && passou_da_hora(0, h, 180, Some(1)));
    }
}
