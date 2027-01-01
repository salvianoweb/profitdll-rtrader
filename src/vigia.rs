//! O que vigia de fora: a DLL congelada, a cotacao calada ou atrasada e a ordem esquecida em outra tela. So' regras; quem le o
//! log e quem sai do processo e' o executor. Em qualquer duvida a resposta e' seguir como esta'.

use crate::ajustes::Ajustes;
use crate::mesa::Ns;
use crate::relogio::segundo_do_dia;
use crate::tipos::*;
use std::time::Duration;

const S: Ns = 1_000_000_000;
/// O codigo de saida que a linha de comando entende como "suba de novo".
pub const SUBIR_DE_NOVO: i32 = 75;
/// Subir de novo sem que nada tenha caido: a subida que nao chegou ao fim.
pub const TENTAR_DE_NOVO: i32 = 77;

// ------------------------------------------------------------------------------------------------ a DLL congelada
/// Nenhum aviso da DLL E o log dela parado ha' `vigia_dll_limite_s`.
pub fn congelou(aj: &Ajustes, agora: Ns, ultimo_aviso: Ns, ultimo_log: Ns) -> bool {
    let limite = (aj.vigia_dll_limite_s * S as f64) as Ns;
    aj.vigia_dll_ligado && agora - ultimo_aviso >= limite && agora - ultimo_log >= limite
}

/// Congelada: sair para a linha de comando subir de novo? No maximo 2 vezes por hora (`relancou`: quando foram).
pub fn relancar(aj: &Ajustes, agora: Ns, relancou: &[Ns]) -> bool {
    aj.vigia_dll_relancar && relancou.iter().filter(|t| agora - **t < 3600 * S).count() < 2
}

/// Congelada, e o `relancar` disse que nao: por que, uma vez por minuto (`disse` = a ultima).
pub fn por_que_nao_sobe(aj: &Ajustes, agora: Ns, disse: &mut Ns) -> Option<&'static str> {
    if agora - *disse < 60 * S {
        return None;
    }
    *disse = agora;
    Some(if aj.vigia_dll_relancar { "ja' subiu 2 vezes nesta hora" } else { "o vigia_dll_relancar esta' desligado" })
}

// ------------------------------------------------------------------------------------------------ a chamada que nao volta
/// Uma ordem ha' mais de 10 s dentro da DLL, ou uma leitura ha' mais de 30 (`envia` e `ouve`: desde quando, 0 = fora). So'
/// subir de novo resolve.
pub fn preso(t: Ns, envia: Ns, ouve: Ns) -> Option<&'static str> {
    [(envia, 10, "a ordem"), (ouve, 30, "a leitura da conta")].into_iter().find(|x| x.0 != 0 && t - x.0 > x.1 * S).map(|x| x.2)
}

/// Quem sobe e vigia, visto de fora: ele da' voltas o tempo todo, tambem enquanto espera.
#[derive(Default)]
pub struct Batida {
    voltas: u64,
    desde: Duration,
}

impl Batida {
    /// Ha' mais de 5 min sem dar uma volta (`no_ar` = ha' quanto o programa subiu)?
    pub fn parou(&mut self, no_ar: Duration, voltas: u64) -> bool {
        if voltas != self.voltas {
            (self.voltas, self.desde) = (voltas, no_ar);
        }
        no_ar - self.desde > Duration::from_secs(300)
    }
}

// ------------------------------------------------------------------------------------------------ a conexao
/// Uma conexao vista de fora: diz quando cai e quando volta, com o tempo que ficou fora.
#[derive(Default)]
pub struct Fio {
    caiu: Option<Ns>,
}

impl Fio {
    /// `Some(None)` = caiu agora; `Some(Some(x))` = voltou depois de `x`.
    pub fn olhar(&mut self, t: Ns, ligada: bool) -> Option<Option<Ns>> {
        match (self.caiu, ligada) {
            (None, false) => {
                self.caiu = Some(t);
                Some(None)
            }
            (Some(de), true) => {
                self.caiu = None;
                Some(Some(t - de))
            }
            _ => None,
        }
    }
}

// ------------------------------------------------------------------------------------------------ o preco de um ativo
/// Calado por mais que isto, no pregao e fora de leilao, e' de estranhar.
const CALADO: Ns = 2 * S;
/// Com menos negocios num segundo nao se diz nada: a DLL reentrega um ou outro.
const POUCOS: u32 = 5;
/// Segundos seguidos na hora para o atraso acabar.
const NA_HORA: u32 = 5;

/// O preco de um ativo visto de fora: ele se calou, ou chega atrasado. So' avisa: quem decide ja' nao abre com negocio velho.
#[derive(Default)]
pub struct Preco {
    /// desde quando se espera um aviso dele a qualquer momento
    vale: Option<Ns>,
    /// calou-se: desde quando se conta o silencio, e o ultimo aviso
    calou: Option<(Ns, Ns)>,
    /// atrasado: quantos segundos com atraso, quantos na hora desde o ultimo, e o pior em ms
    atraso: Option<(u32, u32, Ms)>,
}

impl Preco {
    /// `ultimo` = quando chegou o ultimo aviso dele; `aberto` = no pregao e fora de leilao; `outros` = algum outro ativo chega.
    pub fn calado(&mut self, t: Ns, ultimo: Ns, aberto: bool, outros: bool) -> Option<String> {
        if let Some((desde, u)) = self.calou {
            if ultimo > u {
                self.calou = None;
                return Some(format!("voltou, depois de {:.1} s sem nenhum aviso", (ultimo - desde) as f64 / 1e9));
            }
        }
        if !aberto {
            self.vale = None;
            return None;
        }
        let desde = ultimo.max(*self.vale.get_or_insert(t));
        if self.calou.is_some() || t - desde < CALADO {
            return None;
        }
        self.calou = Some((desde, ultimo));
        Some(format!("*** nenhum aviso ha' {:.0} s: {} ***", CALADO as f64 / 1e9,
                     if outros { "os outros chegam" } else { "nenhum ativo chega, e' a conexao da cotacao" }))
    }

    /// Uma vez por segundo, com os negocios dele nesse segundo: quantos, quantos chegaram velhos, e o pior atraso em ms.
    pub fn velho(&mut self, (n, velhos, pior): (u32, u32, Ms)) -> Option<String> {
        let atrasou = n >= POUCOS && 2 * velhos > n;
        match &mut self.atraso {
            None if atrasou => {
                self.atraso = Some((1, 0, pior));
                Some(format!("*** os negocios chegam atrasados: {velhos} de {n} no ultimo segundo, o pior de {pior} ms ***"))
            }
            None => None,
            Some(a) if atrasou => {
                *a = (a.0 + 1, 0, a.2.max(pior));
                None
            }
            Some(a) => {
                a.1 += 1;
                let (s, na_hora, pior) = *a;
                (na_hora >= NA_HORA).then(|| {
                    self.atraso = None;
                    format!("os negocios voltaram a chegar na hora: {s} s com atraso, o pior de {pior} ms")
                })
            }
        }
    }
}

/// Antes das 08:57 o motor ainda pode subir de novo sem perder a abertura.
pub fn cedo(agora: Ns) -> bool {
    (8 * 3600..8 * 3600 + 57 * 60).contains(&segundo_do_dia(agora / 1_000_000))
}

// ------------------------------------------------------------------------------------------------ a ordem esquecida
/// Ordens de fora do motor, vivas num ativo sem posicao: depois de 20 s avisa, uma vez por ordem. Nunca cancela.
#[derive(Default)]
pub struct DeFora {
    vistas: Vec<(String, Ns, bool)>,
}

impl DeFora {
    /// `vivas` = as ordens de fora que a corretora mostra agora; `aberto` = o ativo tem posicao. Devolve as que merecem aviso.
    pub fn conferir(&mut self, agora: Ns, vivas: &[(String, Ativo)], aberto: impl Fn(Ativo) -> bool) -> Vec<(String, Ativo)> {
        self.vistas.retain(|v| vivas.iter().any(|x| x.0 == v.0));
        let mut avisar = vec![];
        for (id, a) in vivas {
            let k = match self.vistas.iter().position(|v| v.0 == *id) {
                Some(k) => k,
                None => {
                    self.vistas.push((id.clone(), agora, false));
                    self.vistas.len() - 1
                }
            };
            let v = &mut self.vistas[k];
            if aberto(*a) {
                v.1 = agora; // com posicao ela pode ser a protecao do operador
            } else if !v.2 && agora - v.1 >= 20 * S {
                v.2 = true;
                avisar.push((id.clone(), *a));
            }
        }
        avisar
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn o_ativo_que_se_cala_no_pregao_avisa_uma_vez_e_diz_quanto_durou() {
        let (mut p, t) = (Preco::default(), 1_000 * S);
        // fora da hora, ou no leilao, ninguem estranha; e quando ele acaba o silencio se conta dali
        assert_eq!(p.calado(t, t - 60 * S, false, true), None);
        assert_eq!(p.calado(t + S, t - 60 * S, true, true), None);
        assert_eq!(p.calado(t + 3 * S - 1, t - 60 * S, true, true), None);
        let x = p.calado(t + 3 * S, t - 60 * S, true, true).unwrap();
        assert!(x.contains("os outros chegam"), "{x}");
        assert_eq!(p.calado(t + 4 * S, t - 60 * S, true, true), None, "uma vez");
        assert_eq!(p.calado(t + 5 * S, t + 5 * S, true, true).as_deref(), Some("voltou, depois de 4.0 s sem nenhum aviso"));
        // chegando, nada a dizer; e o silencio seguinte e' outro
        assert_eq!(p.calado(t + 6 * S, t + 5 * S, true, true), None);
        let x = p.calado(t + 7 * S, t + 5 * S, true, false).unwrap();
        assert!(x.contains("nenhum ativo chega"), "a conexao toda: {x}");
        // ele entrou em leilao calado: a volta ainda se diz
        assert_eq!(p.calado(t + 8 * S, t + 5 * S, false, false), None);
        assert!(p.calado(t + 9 * S, t + 9 * S, false, true).is_some());
    }

    #[test]
    fn os_negocios_que_chegam_velhos_avisam_uma_vez_por_episodio() {
        let mut p = Preco::default();
        assert_eq!(p.velho((4, 4, 900)), None, "poucos: um negocio reentregue nao e' um atraso");
        assert_eq!(p.velho((10, 5, 900)), None, "a metade, e nao mais");
        let x = p.velho((10, 6, 1_200)).unwrap();
        assert!(x.starts_with("***") && x.contains("1200 ms"), "{x}");
        assert_eq!(p.velho((10, 10, 5_300)), None, "o mesmo episodio");
        for _ in 0..4 {
            assert_eq!(p.velho((50, 0, 30)), None);
        }
        assert_eq!(p.velho((10, 9, 700)), None, "voltou a atrasar antes de 5 s: ainda e' o mesmo");
        for _ in 0..4 {
            assert_eq!(p.velho((0, 0, 0)), None);
        }
        assert_eq!(p.velho((50, 0, 30)).as_deref(), Some("os negocios voltaram a chegar na hora: 3 s com atraso, o pior de 5300 ms"));
        assert!(p.velho((10, 6, 600)).is_some(), "outro episodio");
    }

    /// O arranque le o codigo da saida. O que nao e' queda (a subida que nao chegou ao fim) nao pode contar
    /// como uma: o dia ficaria sem o livro ordem a ordem.
    #[test]
    fn o_arranque_so_conta_como_queda_o_que_caiu() {
        let bat = include_str!("../subir.bat");
        let linha = |x: &str| bat.lines().filter(|l| l.contains(x)).map(str::trim).collect::<Vec<_>>();
        assert_eq!(linha("QUEDAS+="), [format!("if not \"!RC!\"==\"{TENTAR_DE_NOVO}\" set /a QUEDAS+=1")]);
        assert_eq!(linha("RT_QUEDAS="), ["set \"RT_QUEDAS=!QUEDAS!\""]);
        // e os dois sobem de novo: so' estes acabam
        assert_eq!(linha("set \"CAIU=\""), ["for %%c in (0 1 2 76 -1073741510) do if \"!RC!\"==\"%%c\" set \"CAIU=\""]);
        assert!(![0, 1, 2, 76].contains(&TENTAR_DE_NOVO) && TENTAR_DE_NOVO != SUBIR_DE_NOVO);
    }

    #[test]
    fn a_conexao_diz_quando_cai_e_quanto_ficou_fora() {
        let mut f = Fio::default();
        assert_eq!(f.olhar(0, true), None);
        assert_eq!(f.olhar(S, false), Some(None));
        assert_eq!(f.olhar(2 * S, false), None, "uma vez por queda");
        assert_eq!(f.olhar(4 * S, true), Some(Some(3 * S)));
        assert_eq!(f.olhar(5 * S, true), None);
    }

    #[test]
    fn congelada_so_com_os_dois_parados() {
        let t = 100_000 * S;
        let mut aj = Ajustes::default();
        assert!(congelou(&aj, t, t - 31 * S, t - 31 * S));
        assert!(!congelou(&aj, t, t - 31 * S, t - 2 * S), "o log anda: e' so' falta de negocio");
        assert!(!congelou(&aj, t, t - 2 * S, t - 99 * S));
        assert!(!relancar(&aj, t, &[t - 60 * S, t - 1800 * S]), "2 por hora");
        assert!(relancar(&aj, t, &[t - 60 * S, t - 3700 * S]));
        aj.vigia_dll_limite_s = 60.0;
        assert!(!congelou(&aj, t, t - 31 * S, t - 31 * S) && congelou(&aj, t, t - 61 * S, t - 61 * S));
        aj.vigia_dll_relancar = false;
        assert!(!relancar(&aj, t, &[]));
        aj.vigia_dll_ligado = false;
        assert!(!congelou(&aj, t, t - 99 * S, t - 99 * S));
    }

    #[test]
    fn congelada_sem_subir_de_novo_diz_o_porque_uma_vez_por_minuto() {
        let (t, mut aj, mut disse) = (100_000 * S, Ajustes::default(), i64::MIN / 2);
        assert_eq!(por_que_nao_sobe(&aj, t, &mut disse), Some("ja' subiu 2 vezes nesta hora"));
        assert_eq!(por_que_nao_sobe(&aj, t + 59 * S, &mut disse), None);
        assert!(por_que_nao_sobe(&aj, t + 60 * S, &mut disse).is_some());
        aj.vigia_dll_relancar = false;
        assert_eq!(por_que_nao_sobe(&aj, t + 120 * S, &mut disse), Some("o vigia_dll_relancar esta' desligado"));
    }

    #[test]
    fn a_ordem_esquecida_avisa_uma_vez() {
        let mut f = DeFora::default();
        let v = [("9".to_string(), Ativo::Bit)];
        assert!(f.conferir(0, &v, |_| true).is_empty());
        assert!(f.conferir(30 * S, &v, |_| true).is_empty(), "com posicao e' protecao");
        assert!(f.conferir(40 * S, &v, |_| false).is_empty());
        assert_eq!(f.conferir(51 * S, &v, |_| false).len(), 1);
        assert!(f.conferir(80 * S, &v, |_| false).is_empty());
        f.conferir(81 * S, &[], |_| false);
        assert!(f.vistas.is_empty());
    }

    #[test]
    fn quem_esta_preso_na_dll() {
        let t = 100_000 * S;
        assert_eq!(preso(t, 0, 0), None);
        assert_eq!(preso(t, t - 9 * S, t - 29 * S), None, "uma leitura lenta nao tira os sinais do dia");
        assert_eq!(preso(t, t - 11 * S, 0), Some("a ordem"));
        assert_eq!(preso(t, 0, t - 31 * S), Some("a leitura da conta"));
    }

    #[test]
    fn a_subida_e_a_ronda_que_param_se_veem_e_a_que_so_espera_nao() {
        let s = Duration::from_secs;
        // presa na 1a chamada da subida
        let mut b = Batida::default();
        assert!(!b.parou(s(299), 0));
        assert!(b.parou(s(301), 0), "sem prazo, o dia passava sem motor");
        // espera 10 min pelo servidor, dando voltas; depois para no meio do pregao
        let mut b = Batida::default();
        assert!((0..600).all(|k| !b.parou(s(k), k)));
        assert!(!b.parou(s(899), 599) && b.parou(s(900), 599));
    }
}
