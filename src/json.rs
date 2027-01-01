//! O JSON dos comandos e do estado: so' o que o MCP usa.

use std::fmt;

#[derive(Clone, Debug, PartialEq)]
pub enum J {
    Nulo,
    Bool(bool),
    Num(f64),
    Texto(String),
    Lista(Vec<J>),
    Obj(Vec<(String, J)>),
}

impl J {
    pub fn get(&self, k: &str) -> &J {
        match self {
            J::Obj(v) => v.iter().find(|x| x.0 == k).map_or(&J::Nulo, |x| &x.1),
            _ => &J::Nulo,
        }
    }
    /// Numero, ou texto que e' um numero (o MCP manda dos dois jeitos).
    pub fn num(&self) -> Option<f64> {
        match self {
            J::Num(x) => Some(*x),
            J::Bool(b) => Some(f64::from(*b)),
            J::Texto(s) => s.trim().replace(',', ".").parse().ok(),
            _ => None,
        }
        .filter(|x: &f64| x.is_finite())
    }
    pub fn int(&self) -> Option<i64> {
        self.num().filter(|x| x.fract() == 0.0 && x.abs() < 9e15).map(|x| x as i64)
    }
    pub fn texto(&self) -> &str {
        if let J::Texto(s) = self { s.trim() } else { "" }
    }
    pub fn sim(&self) -> bool {
        match self {
            J::Bool(b) => *b,
            J::Num(x) => *x != 0.0,
            J::Texto(s) => matches!(s.trim().to_lowercase().as_str(), "1" | "true" | "sim" | "ligar" | "on"),
            _ => false,
        }
    }
    pub fn lista(&self) -> &[J] {
        if let J::Lista(v) = self { v } else { &[] }
    }

    pub fn ler(s: &str) -> Result<J, String> {
        let mut p = Leitor { b: s.as_bytes(), i: 0 };
        let v = p.valor(0)?;
        p.espaco();
        if p.i < p.b.len() { Err(p.erro("sobrou texto")) } else { Ok(v) }
    }
}

impl From<f64> for J { fn from(x: f64) -> J { if x.is_finite() { J::Num(x) } else { J::Nulo } } }
impl From<i64> for J { fn from(x: i64) -> J { J::Num(x as f64) } }
impl From<bool> for J { fn from(x: bool) -> J { J::Bool(x) } }
impl From<&str> for J { fn from(x: &str) -> J { J::Texto(x.into()) } }
impl From<String> for J { fn from(x: String) -> J { J::Texto(x) } }
impl From<Vec<J>> for J { fn from(x: Vec<J>) -> J { J::Lista(x) } }
impl<T: Into<J>> From<Option<T>> for J { fn from(x: Option<T>) -> J { x.map_or(J::Nulo, Into::into) } }

/// `obj!{"ok" => true, "qtd" => 2i64}`
#[macro_export]
macro_rules! obj {
    ($($k:expr => $v:expr),* $(,)?) => { $crate::json::J::Obj(vec![$(($k.to_string(), $crate::json::J::from($v))),*]) };
}

impl fmt::Display for J {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            J::Nulo => f.write_str("null"),
            J::Bool(b) => write!(f, "{b}"),
            J::Num(x) => write!(f, "{x}"),
            J::Texto(s) => {
                f.write_str("\"")?;
                for c in s.chars() {
                    match c {
                        '"' => f.write_str("\\\"")?,
                        '\\' => f.write_str("\\\\")?,
                        '\n' => f.write_str("\\n")?,
                        c if (c as u32) < 32 => write!(f, "\\u{:04x}", c as u32)?,
                        c => write!(f, "{c}")?,
                    }
                }
                f.write_str("\"")
            }
            J::Lista(v) => {
                f.write_str("[")?;
                for (i, x) in v.iter().enumerate() {
                    write!(f, "{}{x}", if i > 0 { ", " } else { "" })?;
                }
                f.write_str("]")
            }
            J::Obj(v) => {
                f.write_str("{")?;
                for (i, (k, x)) in v.iter().enumerate() {
                    write!(f, "{}{}: {x}", if i > 0 { ", " } else { "" }, J::Texto(k.clone()))?;
                }
                f.write_str("}")
            }
        }
    }
}

struct Leitor<'a> {
    b: &'a [u8],
    i: usize,
}

impl Leitor<'_> {
    fn erro(&self, m: &str) -> String {
        format!("JSON invalido na posicao {}: {m}", self.i)
    }
    fn espaco(&mut self) {
        while self.b.get(self.i).is_some_and(|c| c.is_ascii_whitespace()) {
            self.i += 1;
        }
    }
    fn come(&mut self, c: u8) -> bool {
        self.espaco();
        let sim = self.b.get(self.i) == Some(&c);
        self.i += usize::from(sim);
        sim
    }
    fn valor(&mut self, fundo: u32) -> Result<J, String> {
        if fundo > 32 {
            return Err(self.erro("fundo demais"));
        }
        self.espaco();
        for (t, v) in [("null", J::Nulo), ("true", J::Bool(true)), ("false", J::Bool(false))] {
            if self.b[self.i..].starts_with(t.as_bytes()) {
                self.i += t.len();
                return Ok(v);
            }
        }
        match self.b.get(self.i) {
            Some(b'"') => Ok(J::Texto(self.texto()?)),
            Some(b'[') => {
                self.i += 1;
                let mut v = Vec::new();
                if self.come(b']') {
                    return Ok(J::Lista(v));
                }
                loop {
                    v.push(self.valor(fundo + 1)?);
                    if self.come(b']') {
                        return Ok(J::Lista(v));
                    }
                    if !self.come(b',') {
                        return Err(self.erro("esperava , ou ]"));
                    }
                }
            }
            Some(b'{') => {
                self.i += 1;
                let mut v = Vec::new();
                if self.come(b'}') {
                    return Ok(J::Obj(v));
                }
                loop {
                    self.espaco();
                    let k = self.texto()?;
                    if !self.come(b':') {
                        return Err(self.erro("esperava :"));
                    }
                    v.push((k, self.valor(fundo + 1)?));
                    if self.come(b'}') {
                        return Ok(J::Obj(v));
                    }
                    if !self.come(b',') {
                        return Err(self.erro("esperava , ou }"));
                    }
                }
            }
            Some(b'-' | b'0'..=b'9') => {
                let a = self.i;
                while self.b.get(self.i).is_some_and(|c| matches!(c, b'0'..=b'9' | b'-' | b'+' | b'.' | b'e' | b'E')) {
                    self.i += 1;
                }
                let t = std::str::from_utf8(&self.b[a..self.i]).unwrap_or("");
                t.parse().map(J::Num).map_err(|_| self.erro("numero"))
            }
            _ => Err(self.erro("valor")),
        }
    }
    fn texto(&mut self) -> Result<String, String> {
        if self.b.get(self.i) != Some(&b'"') {
            return Err(self.erro("esperava texto"));
        }
        self.i += 1;
        let mut s = Vec::new();
        loop {
            let c = *self.b.get(self.i).ok_or_else(|| self.erro("texto sem fim"))?;
            self.i += 1;
            match c {
                b'"' => return String::from_utf8(s).map_err(|_| self.erro("texto")),
                b'\\' => {
                    let e = *self.b.get(self.i).ok_or_else(|| self.erro("texto sem fim"))?;
                    self.i += 1;
                    match e {
                        b'n' => s.push(b'\n'),
                        b't' => s.push(b'\t'),
                        b'r' => s.push(b'\r'),
                        b'b' | b'f' => {}
                        b'u' => {
                            let mut u = self.hexa()?;
                            if (0xd800..0xdc00).contains(&u) && self.b[self.i..].starts_with(b"\\u") {
                                self.i += 2;
                                u = 0x10000 + ((u - 0xd800) << 10) + (self.hexa()?.wrapping_sub(0xdc00) & 0x3ff);
                            }
                            let mut t = [0; 4];
                            s.extend_from_slice(char::from_u32(u).unwrap_or('?').encode_utf8(&mut t).as_bytes());
                        }
                        e => s.push(e),
                    }
                }
                c => s.push(c),
            }
        }
    }
    fn hexa(&mut self) -> Result<u32, String> {
        let t = self.b.get(self.i..self.i + 4).and_then(|x| std::str::from_utf8(x).ok()).and_then(|x| u32::from_str_radix(x, 16).ok());
        self.i += 4;
        t.ok_or_else(|| self.erro("\\u"))
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn vai_e_volta() {
        let s = r#"{"id": "a1", "comandos": [{"acao": "ordem_manual", "qtd": 2, "x": -1.5, "ok": true, "n": null, "t": "a\"\\\n\u00e7"}]}"#;
        let j = J::ler(s).unwrap();
        assert_eq!(J::ler(&j.to_string()).unwrap(), j);
        let c = &j.get("comandos").lista()[0];
        assert_eq!((c.get("qtd").int(), c.get("x").num(), c.get("t").texto()), (Some(2), Some(-1.5), "a\"\\\nç"));
        assert_eq!(J::ler("\"\\ud83d\\ude00\"").unwrap().texto(), "😀");
    }

    #[test]
    fn o_que_nao_presta_da_erro_e_nunca_cai() {
        for s in ["", "{", "[1,", "{\"a\" 1}", "{\"a\":1}x", "\"\\u12", "nul", "-", "{\"a\":}", &"[".repeat(99)] {
            assert!(J::ler(s).is_err(), "{s}");
        }
    }

    #[test]
    fn numero_em_texto() {
        assert_eq!(J::from("1,5").num(), Some(1.5));
        assert_eq!(J::Num(1.5).int(), None);
        assert_eq!(J::from(f64::INFINITY), J::Nulo);
    }
}
