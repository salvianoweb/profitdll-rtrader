//! Qual ordem do motor e' qual ordem da DLL. Quem envia escreve; quem ouve os avisos le.

use crate::mesa::Ns;
use crate::tipos::Ref;
use std::collections::HashMap;

/// O ultimo pedido feito a' corretora sobre uma ordem: a resposta dela nao diz a que pedido responde.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pedido {
    Envio,
    Cancelar,
    Alterar { qtd: i64, preco: f64, disparo: f64, desde: Ns },
}

#[derive(Default)]
pub struct Mapa {
    de: HashMap<Ref, i64>,
    para: HashMap<i64, (Ref, Pedido)>,
    /// um envio comecou e ainda nao voltou: o aviso de uma ordem desconhecida pode ser o dele
    pub enviando: bool,
}

impl Mapa {
    pub fn por(&mut self, r: Ref, local: i64) {
        // Se um id for reaproveitado, a referencia antiga nao pode mais
        // consultar, cancelar nem alterar a ordem nova (e vice-versa).
        if let Some(antigo) = self.de.insert(r, local) {
            if antigo == local {
                return; // repetir a mesma associacao nao apaga um pedido em curso
            }
            self.para.remove(&antigo);
        }
        if let Some((anterior, _)) = self.para.insert(local, (r, Pedido::Envio)) {
            if anterior != r {
                self.de.remove(&anterior);
            }
        }
    }
    pub fn local(&self, r: Ref) -> Option<i64> {
        self.de.get(&r).copied()
    }
    pub fn nossa(&self, local: i64) -> Option<(Ref, Pedido)> {
        self.para.get(&local).copied()
    }
    /// Consulta e registra na mesma secao critica, antes de chamar a DLL.
    pub fn registrar(&mut self, r: Ref, pedido: Pedido) -> Option<i64> {
        let local = self.local(r)?;
        let (dono, atual) = self.para.get_mut(&local)?;
        if *dono != r {
            return None;
        }
        *atual = pedido;
        Some(local)
    }

    /// Enquanto a consulta estava fora da trava, outro pedido pode ter chegado.
    pub fn concluir_alteracao(&mut self, local: i64, r: Ref, pedido: Pedido) -> bool {
        let Some(atual) = self.para.get_mut(&local) else { return false };
        if *atual != (r, pedido) || !matches!(pedido, Pedido::Alterar { .. }) {
            return false;
        }
        atual.1 = Pedido::Envio;
        true
    }

    /// O aviso de recusa so' informa o id local. Consome a alteracao em uma operacao.
    pub fn recusa(&mut self, local: i64) -> Option<(Ref, Pedido)> {
        let atual = self.para.get_mut(&local)?;
        let lido = *atual;
        if matches!(lido.1, Pedido::Alterar { .. }) {
            atual.1 = Pedido::Envio;
        }
        Some(lido)
    }

    pub fn pediu(&mut self, local: i64, p: Pedido) {
        if let Some(x) = self.para.get_mut(&local) {
            x.1 = p;
        }
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn latencia_mapa_troca_os_dois_ids_sem_referencia_soltar_outro_pedido() {
        let mut m = Mapa::default();
        m.por(1, 100);
        m.por(2, 200);
        m.por(1, 200);
        assert_eq!((m.local(2), m.nossa(100)), (None, None));
        assert_eq!(m.registrar(2, Pedido::Cancelar), None);
        let p = Pedido::Alterar { qtd: 2, preco: 123.0, disparo: 0.0, desde: 78 };
        assert_eq!(m.registrar(1, p), Some(200));
        m.por(1, 200);
        assert_eq!(m.nossa(200), Some((1, p)));
        assert!(!m.concluir_alteracao(200, 2, p));
        assert_eq!(m.recusa(200), Some((1, p)));
        assert_eq!(m.nossa(200), Some((1, Pedido::Envio)));
        assert!(!m.concluir_alteracao(200, 1, p));
        assert_eq!(m.registrar(1, Pedido::Cancelar), Some(200));
        assert_eq!(m.recusa(200), Some((1, Pedido::Cancelar)));
        assert_eq!(m.nossa(200), Some((1, Pedido::Cancelar)));
    }
}
