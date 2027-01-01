//! A troca de arquivos com o MCP, como no motor atual: ele grava o pedido, o motor responde e apaga o pedido. Aqui a pasta e'
//! olhada a cada 5 ms (no motor atual, a cada 1 s).

use crate::json::J;
use crate::obj;
use crate::relogio::{aaaammdd, dia_de, hms};
use std::cell::Cell;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const OLHAR: Duration = Duration::from_millis(5);
/// O MCP escreve direto no arquivo: um pedido que ainda nao se entende pode estar no meio da escrita.
const PELA_METADE: Duration = Duration::from_millis(500);
/// Um pedido vale isto: o que ficou na pasta com o motor fora ja' nao e' o que o operador quer agora.
const VALE: Duration = Duration::from_secs(60);

/// Grava inteiro ou nao grava: quem le nunca ve metade.
pub fn gravar(p: &Path, texto: &str) -> io::Result<()> {
    let tmp = p.with_extension("tmp");
    std::fs::write(&tmp, texto)?;
    // o leitor pode estar com o arquivo aberto neste instante
    for _ in 0..50 {
        if std::fs::rename(&tmp, p).is_ok() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    std::fs::rename(&tmp, p)
}

pub struct Pasta {
    pedido: PathBuf,
    resposta: PathBuf,
    desde: Cell<Option<Instant>>,
    /// o que nao foi feito porque passou da hora, para quem escreve o registro
    pub passou: Cell<Option<String>>,
}

impl Pasta {
    pub fn nova(raiz: &Path) -> Pasta {
        Pasta { pedido: raiz.join("robo_multi_comando.json"), resposta: raiz.join("robo_multi_comando_resultado.json"),
                desde: Cell::new(None), passou: Cell::new(None) }
    }

    /// Ha' um pedido? Atende, responde e apaga. O pedido e' apagado ANTES de atender: se o motor cair no meio, uma ordem nunca
    /// sai duas vezes. O que ja' passou da hora so' se responde. Devolve se havia.
    pub fn olhar(&self, atender: impl FnOnce(J) -> J) -> io::Result<bool> {
        // a hora do arquivo antes do texto: se ele for trocado no meio, o novo pode passar por velho, nunca o velho por novo
        let abrir = || -> io::Result<(SystemTime, Vec<u8>)> {
            let mut f = std::fs::File::open(&self.pedido)?;
            let (feito, mut b) = (f.metadata()?.modified()?, vec![]);
            f.read_to_end(&mut b)?;
            Ok((feito, b))
        };
        let (feito, texto) = match abrir() {
            Ok((em, t)) => (em, String::from_utf8_lossy(&t).into_owned()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                self.desde.set(None);
                return Ok(false);
            }
            Err(e) if ocupado(&e) => return Ok(false),
            Err(e) => return Err(e),
        };
        let lido = J::ler(texto.trim_start_matches('\u{feff}'));
        if lido.is_err() {
            let desde = self.desde.get().unwrap_or_else(Instant::now);
            self.desde.set(Some(desde));
            if desde.elapsed() < PELA_METADE {
                return Ok(false);
            }
        }
        match std::fs::remove_file(&self.pedido) {
            Err(e) if ocupado(&e) => return Ok(false), // quem escreveu ainda nao fechou: ninguem atendeu nada
            r => r?,
        }
        self.desde.set(None);
        let r = match lido {
            Ok(j) if feito.elapsed().is_ok_and(|x| x >= VALE) => {
                let ms = feito.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64);
                let d = aaaammdd(dia_de(ms));
                let obs = format!("nao feito, pedido de {} de {:02}/{:02}: so' vale o de menos de {} s; mande de novo se ainda quiser", &hms(ms)[..5],
                                  d % 100, d / 100 % 100, VALE.as_secs());
                self.passou.set(Some(format!("{obs}: {}", j.get("comandos"))));
                obj! {"id" => j.get("id").texto(), "ok" => false, "erro" => obs}
            }
            Ok(j) if !matches!(j.get("id"), J::Nulo) && matches!(j.get("comandos"), J::Lista(_)) => atender(j),
            Ok(j) => obj! {"id" => j.get("id").texto(), "ok" => false, "erro" => "o pedido precisa de id e comandos"},
            Err(e) => obj! {"id" => "", "ok" => false, "erro" => e},
        };
        gravar(&self.resposta, &r.to_string())?;
        Ok(true)
    }
}

/// Outro programa esta' com o arquivo aberto (sem permissao, ou a violacao de compartilhamento do Windows).
fn ocupado(e: &io::Error) -> bool {
    e.kind() == io::ErrorKind::PermissionDenied || matches!(e.raw_os_error(), Some(5 | 32 | 33))
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn atende_uma_vez_e_responde_ate_o_que_nao_presta() {
        let raiz = std::env::temp_dir().join(format!("rtrader_pasta_{}", std::process::id()));
        std::fs::create_dir_all(&raiz).unwrap();
        let p = Pasta::nova(&raiz);
        let resposta = || std::fs::read_to_string(&p.resposta).unwrap();
        assert!(!p.olhar(|_| panic!("nao ha' pedido")).unwrap());
        gravar(&p.pedido, r#"{"id": "7", "comandos": [{"acao": "x"}]}"#).unwrap();
        assert!(p.olhar(|j| obj! {"id" => j.get("id").texto(), "n" => j.get("comandos").lista().len() as i64}).unwrap());
        assert_eq!(resposta(), r#"{"id": "7", "n": 1}"#);
        assert!(!p.olhar(|_| panic!("ja' foi atendido")).unwrap());
        for ruim in ["{\"id\": 1, ", ""] {
            std::fs::write(&p.pedido, ruim).unwrap();
            assert!(!p.olhar(|_| panic!("{ruim}")).unwrap(), "pode estar no meio da escrita");
            std::thread::sleep(PELA_METADE);
            assert!(p.olhar(|_| panic!("{ruim}")).unwrap());
            assert!(resposta().contains("\"ok\": false"), "{ruim}");
        }
        for ruim in ["[]", "{\"comandos\": []}", "{\"id\": \"1\"}"] {
            std::fs::write(&p.pedido, ruim).unwrap();
            assert!(p.olhar(|_| panic!("{ruim}")).unwrap());
            assert!(resposta().contains("\"ok\": false"), "{ruim}");
        }
        std::fs::remove_dir_all(&raiz).unwrap();
    }

    #[test]
    fn o_pedido_que_sobrou_com_o_motor_fora_nao_e_atendido_e_a_resposta_diz_de_quando_ele_e() {
        let raiz = std::env::temp_dir().join(format!("rtrader_velho_{}", std::process::id()));
        std::fs::create_dir_all(&raiz).unwrap();
        let p = Pasta::nova(&raiz);
        let feito_ha = |s: u64| {
            std::fs::write(&p.pedido, r#"{"id": "7", "comandos": [{"acao": "ordem_manual", "lado": 1, "qtd": 1}]}"#).unwrap();
            let em = std::time::SystemTime::now() - Duration::from_secs(s);
            std::fs::File::options().write(true).open(&p.pedido).unwrap().set_modified(em).unwrap();
            hms(em.duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as i64)
        };
        feito_ha(55);
        let mut vezes = 0;
        assert!(p.olhar(|_| {
            vezes += 1;
            J::Nulo
        }).unwrap());
        assert_eq!(vezes, 1, "o de menos de 60 s vale");
        for s in [61, 16 * 3600, 5 * 86_400] {
            let quando = feito_ha(s);
            assert!(p.olhar(|_| panic!("a ordem de {s} s atras ia ao mercado agora")).unwrap());
            let r = J::ler(&std::fs::read_to_string(&p.resposta).unwrap()).unwrap();
            assert_eq!((r.get("id").texto(), r.get("ok")), ("7", &J::Bool(false)));
            assert!(r.get("erro").texto().starts_with(&format!("nao feito, pedido de {}", &quando[..5])), "{r}");
            assert!(!p.pedido.exists(), "nem fica para a proxima subida");
        }
        std::fs::remove_dir_all(&raiz).unwrap();
    }

    #[test]
    fn o_pedido_escrito_aos_pedacos_e_atendido_inteiro_e_uma_vez() {
        use std::io::Write;
        let raiz = std::env::temp_dir().join(format!("rtrader_pedacos_{}", std::process::id()));
        std::fs::create_dir_all(&raiz).unwrap();
        let p = Pasta::nova(&raiz);
        let caminho = p.pedido.clone();
        let escreve = std::thread::spawn(move || {
            for k in 0..20 {
                let mut f = std::fs::File::create(&caminho).unwrap();
                for parte in ["{\"id\": \"", &k.to_string(), "\", \"coman", "dos\": [{\"acao\"", ": \"x\"}]}"] {
                    f.write_all(parte.as_bytes()).unwrap();
                    std::thread::sleep(Duration::from_millis(3));
                }
                drop(f);
                while caminho.exists() {
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
        });
        let mut vistos = vec![];
        while !escreve.is_finished() {
            p.olhar(|j| {
                vistos.push(j.get("id").texto().to_string());
                J::Nulo
            }).unwrap();
        }
        assert_eq!(vistos, (0..20).map(|k| k.to_string()).collect::<Vec<_>>());
        std::fs::remove_dir_all(&raiz).unwrap();
    }
}
