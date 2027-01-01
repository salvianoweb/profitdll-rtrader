//! Qual estacao esta maquina e' e quais contas ela tem: a lista `estacoes.json`, que o instalador preenche e a Estacao 1 guarda no
//! GitHub. As listas de `tests/lista` provam o que se aceita e o que se recusa.
//! Lista ruim e' recusada inteira: na duvida, ninguem opera. Nenhum motivo mostra o numero de uma conta.

use crate::conta::Modalidade;
use crate::json::J;
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Clone, Debug)]
pub struct Estacao {
    pub chave: String,
    /// a Estacao 1: os ajustes dela sao os que as outras copiam
    pub publica: bool,
    maquina: String,
    /// (conta, corretora) de cada modalidade; None = a estacao de dados, que nao opera
    contas: Option<[(String, i32); 3]>,
}

impl Estacao {
    pub fn conta(&self, m: Modalidade) -> (&str, i32) {
        self.contas.as_ref().map_or(("", 0), |c| (&c[m as usize].0, c[m as usize].1))
    }
}

pub struct Lista {
    estacoes: Vec<Estacao>,
    versao: String,
    permanentes: BTreeMap<String, String>,
}

/// O texto como ele esta' no arquivo; None = nao e' texto.
fn cru(j: &J) -> Option<&str> {
    if let J::Texto(s) = j { Some(s) } else { None }
}
fn campos(j: &J) -> Option<&[(String, J)]> {
    if let J::Obj(v) = j { Some(v) } else { None }
}
fn inteiro(j: &J) -> Option<i64> {
    if let J::Num(_) = j { j.int() } else { None }
}
fn limpo(s: &str) -> bool {
    !s.chars().any(|c| (c as u32) < 32 || c as u32 == 127)
}
/// O mesmo campo duas vezes: nao da' para saber qual vale.
fn repete(j: &J) -> bool {
    match j {
        J::Obj(v) => v.iter().enumerate().any(|(i, (k, x))| repete(x) || v[..i].iter().any(|y| y.0 == *k)),
        J::Lista(v) => v.iter().any(repete),
        _ => false,
    }
}

fn uma(n: &str, e: &J) -> Result<Estacao, String> {
    let nome = cru(e.get("nome")).unwrap_or_default();
    if nome.trim().is_empty() || nome.chars().count() > 40 || !limpo(nome) || nome.contains(['"', '\\']) {
        return Err("o nome esta' vazio ou invalido".into());
    }
    let maquina = cru(e.get("maquina")).unwrap_or_default();
    let serve = |c: char, primeira: bool| c.is_ascii_uppercase() || c.is_ascii_digit() || !primeira && "._-".contains(c);
    if maquina.is_empty() || maquina.len() > 63 || !maquina.chars().enumerate().all(|(i, c)| serve(c, i == 0)) {
        return Err("o nome do computador esta' vazio ou invalido".into());
    }
    let liga = |k: &str| if let J::Bool(b) = e.get(k) { Ok(*b) } else { Err(format!("falta o {k} (verdadeiro ou falso)")) };
    let contas = match cru(e.get("papel")) {
        Some("dados") => None,
        Some("motor") => {
            let uma = |k: &str| match e.get("contas").get(k).lista() {
                [conta, corretora] => {
                    let conta = cru(conta).filter(|c| (1..=20).contains(&c.len()) && c.bytes().all(|b| b.is_ascii_digit()));
                    let corretora = inteiro(corretora).filter(|c| (1..=99_999).contains(c));
                    conta.zip(corretora).map(|(c, k)| (c.to_string(), k as i32)).ok_or(format!("a conta {k} e' invalida"))
                }
                _ => Err(format!("falta a conta {k}")),
            };
            Some([uma("real")?, uma("simulador")?, uma("swing")?])
        }
        _ => return Err("o papel e' motor ou dados".into()),
    };
    liga("news_bias")?;
    liga("publica_base")?;
    Ok(Estacao { chave: format!("estacao{n}"), publica: liga("publica_git")?, maquina: maquina.into(), contas })
}

impl Lista {
    pub fn ler(bytes: &[u8]) -> Result<Lista, String> {
        let j = J::ler(std::str::from_utf8(bytes).map_err(|_| "nao e' um texto UTF-8")?)?;
        if repete(&j) {
            return Err("campo repetido".into());
        }
        if inteiro(j.get("formato")) != Some(1) {
            return Err("o formato nao e' o 1".into());
        }
        let todas = campos(j.get("estacoes")).filter(|v| !v.is_empty()).ok_or("nenhuma estacao na lista")?;
        let (mut estacoes, mut maior, mut bases) = (Vec::<Estacao>::new(), 0, 0);
        for (n, e) in todas {
            let numero = n.parse::<i64>().ok().filter(|x| (1..=9999).contains(x) && x.to_string() == *n).ok_or("numero de estacao invalido")?;
            maior = maior.max(numero);
            let nova = uma(n, e).map_err(|m| format!("Estacao {n}: {m}"))?;
            bases += i32::from(e.get("publica_base").sim());
            for x in &estacoes {
                if x.maquina == nova.maquina {
                    return Err(format!("a maquina {} esta' em duas estacoes", x.maquina));
                }
                // dinheiro de verdade: a conta real e a swing
                let dinheiro = |e: &Estacao| e.contas.clone().map_or(vec![], |[real, _, swing]| vec![real, swing]);
                if dinheiro(x).iter().any(|c| dinheiro(&nova).contains(c)) {
                    return Err(format!("a mesma conta esta' na {} e na {}", x.chave, nova.chave));
                }
            }
            estacoes.push(nova);
        }
        if estacoes.iter().filter(|e| e.publica).count() > 1 || bases > 1 {
            return Err("mais de uma estacao publica".into());
        }
        if inteiro(j.get("proximo")).is_none_or(|p| p <= maior) {
            return Err("o proximo numero tem de ser maior que os da lista".into());
        }
        let padrao = j.get("padrao");
        let versao = cru(padrao.get("rtrader").get("versao")).unwrap_or_default();
        let partes: Vec<&str> = versao.split('.').collect();
        if partes.len() != 3 || !partes.iter().all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit())) {
            return Err("a versao do RTrader no padrao e' invalida".into());
        }
        let sha = cru(padrao.get("rtrader").get("sha256")).unwrap_or_default();
        if sha.len() != 64 || !sha.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
            return Err("o SHA-256 do RTrader no padrao e' invalido".into());
        }
        let mut permanentes = BTreeMap::new();
        for (k, v) in campos(padrao.get("permanentes")).ok_or("faltam os ajustes permanentes no padrao")? {
            let v = cru(v).filter(|v| limpo(v) && limpo(k) && !k.is_empty() && !k.contains('=')).ok_or("ajuste permanente invalido no padrao")?;
            permanentes.insert(k.clone(), v.to_string());
        }
        Ok(Lista { estacoes, versao: versao.into(), permanentes })
    }

    /// O que esta maquina tem de diferente da Estacao 1: a versao e os ajustes permanentes (`texto` = o permanentes.txt daqui).
    pub fn difere(&self, texto: &str, versao: &str) -> Vec<String> {
        let mut r = Vec::new();
        if versao != self.versao {
            r.push(format!("RTrader {versao} (na Estacao 1, {})", self.versao));
        }
        let aqui: BTreeMap<&str, &str> = texto.lines().filter(|l| !l.trim_start().starts_with('#'))
            .filter_map(|l| l.split_once('=')).map(|(k, v)| (k.trim(), v.trim())).collect();
        let igual = |a: &str, b: &str| a == b || a.parse::<f64>().ok().zip(b.parse::<f64>().ok()).is_some_and(|(a, b)| a == b);
        for (k, v) in &aqui {
            match self.permanentes.get(*k) {
                Some(la) if igual(la, v) => {}
                Some(la) => r.push(format!("{k}={v} (na Estacao 1, {la})")),
                None => r.push(format!("{k}={v} (na Estacao 1, o padrao)")),
            }
        }
        r.extend(self.permanentes.iter().filter(|(k, _)| !aqui.contains_key(k.as_str())).map(|(k, v)| format!("{k} sem ajuste (na Estacao 1, {v})")));
        r
    }
}

pub fn na_pasta(pasta: &Path) -> Result<Lista, String> {
    let bytes = std::fs::read(pasta.join("estacoes.json")).map_err(|e| format!("nao li o estacoes.json: {e}"))?;
    Lista::ler(&bytes).map_err(|e| format!("estacoes.json: {e}"))
}

/// A estacao desta maquina, com as credenciais dela carregadas. `marca` = a variavel ESTACAO_CREDENCIAIS, que so' o arquivo de
/// credenciais traz: sem ela nao da' para saber de quem sao a chave e a senha, e um login errado ocupa a licenca de outra estacao.
pub fn quem_sou(pasta: &Path, maquina: &str, marca: Option<&str>) -> Result<Estacao, String> {
    let lista = na_pasta(pasta)?;
    let e = lista.estacoes.into_iter().find(|e| e.maquina.eq_ignore_ascii_case(maquina.trim()))
        .ok_or_else(|| format!("a maquina {maquina} nao esta' na lista de estacoes"))?;
    if e.contas.is_none() {
        return Err(format!("a {} e' de dados: nao sobe motor", e.chave));
    }
    match marca.map(str::trim).filter(|m| !m.is_empty()) {
        Some(m) if m.eq_ignore_ascii_case(&e.chave) => Ok(e),
        Some(_) => Err("as credenciais sao de outra estacao".into()),
        None => Err("falta a linha ESTACAO_CREDENCIAIS no arquivo de credenciais".into()),
    }
}
