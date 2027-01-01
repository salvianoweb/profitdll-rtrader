//! A lista de estacoes: cada lista de `tests/lista` com o veredito dela.

use rtrader::conta::Modalidade;
use rtrader::estacoes::{quem_sou, Lista};
use std::path::{Path, PathBuf};

fn casos() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/lista")
}
fn le(nome: &str) -> Lista {
    Lista::ler(&std::fs::read(casos().join(nome)).unwrap()).unwrap()
}
/// Uma pasta com esta lista como estacoes.json.
fn pasta(nome: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("rtrader_estacoes_{}_{nome}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    std::fs::copy(casos().join(nome), d.join("estacoes.json")).unwrap();
    d
}

#[test]
fn o_mesmo_veredito_do_leitor_em_python() {
    let (mut boas, mut ruins) = (0, 0);
    for f in std::fs::read_dir(casos()).unwrap() {
        let f = f.unwrap();
        let nome = f.file_name().into_string().unwrap();
        let r = Lista::ler(&std::fs::read(f.path()).unwrap());
        if nome.starts_with("boa_") {
            assert!(r.is_ok(), "{nome}: {:?}", r.err());
            boas += 1;
        } else {
            let motivo = r.err().unwrap_or_else(|| panic!("{nome} devia ser recusada"));
            assert!(!motivo.is_empty() && !["1001", "1002", "2001"].iter().any(|c| motivo.contains(c)), "{nome}: {motivo}");
            ruins += 1;
        }
    }
    assert!(boas >= 4 && ruins >= 55, "{boas} boas e {ruins} ruins");
}

#[test]
fn cada_maquina_so_tem_as_contas_dela() {
    let d = pasta("boa_tres.json");
    let e = quem_sou(&d, "pc-dois", Some(" ESTACAO2 ")).unwrap();
    assert_eq!((e.chave.as_str(), e.publica), ("estacao2", false));
    assert_eq!([Modalidade::Real, Modalidade::Simulador, Modalidade::Swing].map(|m| e.conta(m)), [("1002", 50004), ("2002", 15008), ("1002", 53)]);
    assert!(quem_sou(&d, "PC-UM", Some("estacao1")).unwrap().publica);
    for (maquina, marca, diz) in [("PC-NOVE", Some("estacao1"), "PC-NOVE"), ("", Some("estacao1"), "lista"),
                                  ("PC-TRES", Some("estacao3"), "dados"),
                                  ("PC-UM", None, "ESTACAO_CREDENCIAIS"), ("PC-UM", Some(""), "ESTACAO_CREDENCIAIS"),
                                  ("PC-UM", Some("estacao2"), "outra estacao")] {
        let erro = quem_sou(&d, maquina, marca).err().unwrap_or_else(|| panic!("{maquina} {marca:?}"));
        assert!(erro.contains(diz), "{maquina} {marca:?}: {erro}");
    }
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn sem_a_lista_ou_com_ela_quebrada_ninguem_sobe() {
    let vazia = std::env::temp_dir().join(format!("rtrader_estacoes_{}_nenhuma", std::process::id()));
    std::fs::create_dir_all(&vazia).unwrap();
    assert!(quem_sou(&vazia, "PC-UM", Some("estacao1")).err().unwrap().contains("estacoes.json"));
    std::fs::remove_dir_all(vazia).unwrap();
    for nome in ["ruim_cortada.json", "ruim_vazia.json", "ruim_real_de_outra.json"] {
        let d = pasta(nome);
        assert!(quem_sou(&d, "PC-UM", Some("estacao1")).err().unwrap().contains("estacoes.json"), "{nome}");
        std::fs::remove_dir_all(d).unwrap();
    }
}

#[test]
fn diz_o_que_esta_diferente_da_estacao_1() {
    let l = le("boa_uma.json");
    let igual = "margem_contrato|WDO=130\r\n# comentario\n\n margem_contrato|BIT = 60.0 \n";
    assert_eq!(l.difere(igual, "1.3.0"), Vec::<String>::new());
    assert_eq!(l.difere("margem_contrato|BIT=50\nlimite_contratos_total=20\n", "1.2.0"),
               ["RTrader 1.2.0 (na Estacao 1, 1.3.0)", "limite_contratos_total=20 (na Estacao 1, o padrao)", "margem_contrato|BIT=50 (na Estacao 1, 60)",
                "margem_contrato|WDO sem ajuste (na Estacao 1, 130)"]);
}
