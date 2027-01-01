//! A documentacao nao pode mentir: os comandos de docs/COMANDOS.md rodam no motor de verdade, com a corretora de mentira; o
//! estacoes.json de docs/INSTALAR.md e' aceito; e a tabela de docs/PROTECOES.md e' a dos ajustes do codigo.

use rtrader::ajustes::Ajustes;
use rtrader::comandos::{Comandos, Mundo};
use rtrader::corretora::{Corretora, Jeito};
use rtrader::json::J;
use rtrader::nucleo::Nucleo;
use rtrader::tipos::*;

const MS: i64 = 1_000_000;
const DEZ_HORAS: i64 = (1_797_217_200_000 + 10 * 3_600_000) * MS; // 14/12/2026 10:00 de Brasilia
const CALMA: Jeito = Jeito { ida_entrada: (10, 10), ida: (10, 10), volta: (5, 5), deslize: 0.0, recusa: 0.0, parcial: 0.0, some: 0.0 };

fn doc(nome: &str) -> String {
    std::fs::read_to_string(format!("docs/{nome}")).unwrap().replace("\r\n", "\n")
}

/// Os blocos ```json do documento.
fn blocos(texto: &str) -> Vec<String> {
    texto.split("```json\n").skip(1).map(|b| b.split("```").next().unwrap().to_string()).collect()
}

/// Um motor da conta real, as 10:00, comprado em 1 WIN e 1 WDO se `aberto`. Devolve a resposta do comando.
fn mandar(comando: &J, aberto: bool) -> J {
    let mut n = Nucleo::novo(Ajustes::default());
    let (mut k, _) = Comandos::novo(&mut n, "", true);
    let (mut c, mut t, mut fatos, mut fora) = (Corretora::nova(CALMA, 7), DEZ_HORAS, vec![], vec![]);
    for (a, p) in Ativo::TODOS.into_iter().zip([166_500.0, 5_500.0, 500_000.0]) {
        let mut out = vec![];
        c.negocio(t, a, p);
        n.evento(t, &Evento::Negocio(a, Negocio { ms: t / MS, preco: p, qtd: 1, tipo: 2, ..Default::default() }), &mut out, &mut fatos);
    }
    let abre = |a: &str| J::ler(&format!(r#"{{"acao": "ordem_manual", "label": "{a}", "lado": 1, "qtd": 1}}"#)).unwrap();
    let antes = if aberto { vec![abre("WIN"), abre("WDO")] } else { vec![] };
    let mut r = J::Nulo;
    for x in antes.iter().chain([comando]) {
        let mut out = vec![];
        r = k.um(&mut Mundo { n: &mut n, agora: t, out: &mut out, fatos: &mut fatos, fora: &mut fora }, x);
        c.receber(t, &out, |_| false);
        for _ in 0..40 {
            t += 5 * MS;
            c.chegar(t);
            while let Some((_, ev)) = c.aviso(t) {
                let mut out = vec![];
                n.evento(t, &ev, &mut out, &mut fatos);
                c.receber(t, &out, |_| false);
            }
        }
    }
    if aberto && comando.get("acao").texto() == "listar_manual" {
        assert_eq!(r.get("pos").int(), Some(1), "a posicao do exemplo abriu");
    }
    r
}

#[test]
fn todo_comando_da_documentacao_e_aceito() {
    let mut quantos = 0;
    for b in blocos(&doc("COMANDOS.md")) {
        for linha in b.lines() {
            let j = J::ler(linha).unwrap_or_else(|e| panic!("{linha}: {e}"));
            let mut dentro = vec![];
            if j.get("acao").texto().is_empty() {
                dentro.extend(j.get("comandos").lista().iter().cloned());
                j.get("agendamentos").lista().iter().for_each(|a| dentro.extend(a.get("comandos").lista().iter().cloned()));
            } else {
                dentro.push(j);
            }
            assert!(!dentro.is_empty(), "sem comando: {linha}");
            for c in dentro {
                let aberto = matches!(c.get("acao").texto(), "fechar" | "set_stop" | "set_alvo" | "set_trailing" | "manual_operacao" | "listar_manual");
                let r = mandar(&c, aberto);
                assert!(r.get("ok").sim(), "{c} -> {r}");
                quantos += 1;
            }
        }
    }
    assert!(quantos >= 30, "so' {quantos} exemplos: os blocos mudaram de forma?");
    let ruim = J::ler(r#"{"acao": "inventado"}"#).unwrap();
    assert!(!mandar(&ruim, false).get("ok").sim(), "um comando que nao existe tem de ser recusado");
}

#[test]
fn a_tabela_dos_ajustes_e_a_do_codigo() {
    let texto = doc("PROTECOES.md");
    let tabela = texto.split("## Os ajustes e seus padrões").nth(1).unwrap();
    let (aj, mut quantos) = (Ajustes::default(), 0);
    for l in tabela.lines().filter(|l| l.starts_with("| `")) {
        let c: Vec<&str> = l.split('|').map(str::trim).collect();
        let nome = c[1].trim_matches('`');
        let diz: Vec<f64> = c[2].split('/').map(|x| x.trim().parse().unwrap_or_else(|_| panic!("{l}"))).collect();
        let vale: Vec<f64> = if Ajustes::POR_ATIVO.contains(&nome) {
            Ativo::TODOS.iter().map(|a| aj.ler(nome, Some(*a)).unwrap()).collect()
        } else {
            vec![aj.ler(nome, None).unwrap_or_else(|| panic!("o ajuste {nome} nao existe"))]
        };
        assert_eq!(diz, vale, "{nome}");
        quantos += 1;
    }
    assert!(quantos >= 20, "so' {quantos} ajustes na tabela");
    assert_eq!((aj.nivel_perda(), aj.nivel_meta()), (Some(-200.0), Some(250.0)), "o texto diz R$ 200 e R$ 250");
}

#[test]
fn o_estacoes_json_da_instalacao_serve() {
    let b = blocos(&doc("INSTALAR.md"));
    let lista = b.iter().find(|x| x.contains("\"estacoes\"")).unwrap();
    let pasta = std::env::temp_dir().join(format!("rtrader_documentos_{}", std::process::id()));
    std::fs::create_dir_all(&pasta).unwrap();
    std::fs::write(pasta.join("estacoes.json"), lista).unwrap();
    let e = rtrader::estacoes::quem_sou(&pasta, "MEU-COMPUTADOR", Some("estacao1"));
    std::fs::remove_dir_all(&pasta).unwrap();
    assert_eq!(e.unwrap().conta(rtrader::conta::Modalidade::Simulador), ("2001", 90001));
}
