//! Os ajustes ao vivo (`set_risco_ordens`), com os nomes e os padroes do motor atual. Uma tabela so': o nome do comando, o
//! campo, a faixa aceita. O ajuste vale no evento seguinte.

use crate::tipos::{Ativo, N_ATIVOS};

#[derive(Clone, Debug, PartialEq)]
pub struct Ajustes {
    pub capital_alocado: f64,
    /// a perda do dia (o nome e' o do motor antigo)
    pub pct_liquidacao: f64,
    /// o fundo: a perda que liquida a conta mesmo com a trava da perda do dia suspensa ou afrouxada
    pub pct_liquidacao_total: f64,
    pub meta_liquida_pct: f64,
    pub ir_pct: f64,
    pub pct_alerta: f64,
    pub margem_contrato: [f64; N_ATIVOS],
    pub entrada_ini_hhmm: [i64; N_ATIVOS],
    pub entrada_fim_hhmm: [i64; N_ATIVOS],
    pub teto_contratos: [i64; N_ATIVOS],
    pub max_ordens_minuto: i64,
    pub estagionamento_min_s: f64,
    pub oco_ligado: bool,
    pub oco_folga_stop_reais: f64,
    pub oco_alterar_min_s: f64,
    pub oco_cancel_espera_s: f64,
    pub oco_max_falhas: i64,
    pub perda_max_semana: f64,
    pub perda_max_mes: f64,
    pub manual_ignora_risco: bool,
    pub adocao_desktop_manual: bool,
    pub ordem_de_fora_aviso: bool,
    /// 1 = o teto do dia do ativo conta a posicao aberta
    pub limite_ativo_inclui_flutuante: bool,
    pub perda_dia_inclui_flutuante: bool,
    /// > 0 = a entrada a mercado vai como limite ate' este R$ por contrato alem do livro
    pub colar_entrada_reais: f64,
    /// perto de noticia importante o sinal nao entra (o operador entra)
    pub noticia_bloqueio_ligado: bool,
    pub noticia_bloqueio_antes_min: f64,
    pub noticia_bloqueio_depois_min: f64,
    pub noticia_bloqueio_estrelas: i64,
    pub vigia_dll_ligado: bool,
    pub vigia_dll_relancar: bool,
    pub vigia_dll_limite_s: f64,
    /// de quantos se grava o livro ordem a ordem, para os estudos: 0 nenhum, 1 o WIN, 2 o WIN e o WDO
    pub livro_de_ofertas: i64,
    /// a gestao de risco da conta (0 = desligado): a perda do dia em R$, a queda desde o pico do dia, as perdas seguidas e os
    /// contratos por ativo e somados. O manual que ignora o risco nao passa por ela.
    pub perda_maxima_dia_global: f64,
    pub drawdown_maximo: f64,
    pub perdas_consecutivas_max: i64,
    pub limite_contratos_individual: i64,
    pub limite_contratos_total: i64,
    /// R$ por contrato e por lado
    pub custo: [f64; N_ATIVOS],
}

/// Os capitais padrao de cada conta (R$).
pub const CAPITAL_SIMULADOR: f64 = 100_000.0;
pub const CAPITAL_REAL: f64 = 10_000.0;
pub const CAPITAL_SWING: f64 = 20_000.0;

impl Default for Ajustes {
    fn default() -> Ajustes {
        Ajustes {
            capital_alocado: CAPITAL_REAL, pct_liquidacao: 0.02, pct_liquidacao_total: 0.50, meta_liquida_pct: 0.02, ir_pct: 0.20, pct_alerta: 0.80,
            margem_contrato: [155.0, 150.0, 100.0], entrada_ini_hhmm: [900; 3], entrada_fim_hhmm: [1830, 1830, 2000],
            teto_contratos: [1000, 800, 20], max_ordens_minuto: 30, estagionamento_min_s: 2.0, oco_ligado: true,
            oco_folga_stop_reais: 20.0, oco_alterar_min_s: 1.0, oco_cancel_espera_s: 3.0, oco_max_falhas: 3,
            perda_max_semana: 0.0, perda_max_mes: 0.0, manual_ignora_risco: true, adocao_desktop_manual: true,
            ordem_de_fora_aviso: true, limite_ativo_inclui_flutuante: true, perda_dia_inclui_flutuante: false,
            colar_entrada_reais: 0.0, noticia_bloqueio_ligado: false, noticia_bloqueio_antes_min: 5.0,
            noticia_bloqueio_depois_min: 5.0, noticia_bloqueio_estrelas: 3, vigia_dll_ligado: true, vigia_dll_relancar: true,
            vigia_dll_limite_s: 30.0, livro_de_ofertas: 0, perda_maxima_dia_global: 1000.0,
            drawdown_maximo: 1500.0, perdas_consecutivas_max: 8, limite_contratos_individual: 10, limite_contratos_total: 10, custo: [0.25, 1.20, 0.25],
        }
    }
}

macro_rules! tabela {
    ($self:ident, $ativo:ident, $v:ident; conta: $($c:ident $a:literal $b:literal),*; inteiro: $($i:ident $ia:literal $ib:literal),*;
     chave: $($k:ident),*; ativo: $($p:ident $pa:literal $pb:literal $pt:ty),*) => {
        /// Os que valem por ativo.
        pub const POR_ATIVO: &'static [&'static str] = &[$(stringify!($p),)*];

        /// Os nomes aceitos, na ordem da tabela.
        pub const NOMES: &'static [&'static str] = &[$(stringify!($c),)* $(stringify!($i),)* $(stringify!($k),)* $(stringify!($p),)*];

        /// Muda um ajuste. O erro diz o que esta' errado, na lingua do operador.
        pub fn mudar(&mut $self, nome: &str, $ativo: Option<Ativo>, $v: f64) -> Result<(), String> {
            if !$v.is_finite() {
                return Err(format!("{nome}: o valor nao e' um numero"));
            }
            let faixa = |a: f64, b: f64| if (a..=b).contains(&$v) { Ok(()) } else { Err(format!("{nome}: {} fora de {a} a {b}", $v)) };
            match nome {
                $(stringify!($c) => { faixa($a, $b)?; $self.$c = $v; })*
                $(stringify!($i) => { faixa($ia, $ib)?; $self.$i = $v as i64; })*
                $(stringify!($k) => { faixa(0.0, 1.0)?; $self.$k = $v != 0.0; })*
                $(stringify!($p) => {
                    faixa($pa, $pb)?;
                    let a = $ativo.ok_or_else(|| format!("{nome}: diga o ativo (WIN, WDO ou BIT)"))?;
                    $self.$p[a as usize] = $v as $pt;
                })*
                _ => return Err(format!("nao conheco o ajuste '{nome}'")),
            }
            Ok(())
        }

        /// O valor de agora; `None` = nome desconhecido, ou por ativo sem dizer qual.
        pub fn ler(&$self, nome: &str, $ativo: Option<Ativo>) -> Option<f64> {
            match nome {
                $(stringify!($c) => Some($self.$c),)*
                $(stringify!($i) => Some($self.$i as f64),)*
                $(stringify!($k) => Some(f64::from($self.$k)),)*
                $(stringify!($p) => $ativo.map(|a| $self.$p[a as usize] as f64),)*
                _ => None,
            }
        }
    };
}

impl Ajustes {
    tabela!(self, ativo, v;
        conta: capital_alocado 0.0 1e9, pct_liquidacao 0.0 1.0, pct_liquidacao_total 0.0 1.0, meta_liquida_pct 0.0 10.0, ir_pct 0.0 0.9, pct_alerta 0.0 1.0,
               estagionamento_min_s 0.0 3600.0, oco_folga_stop_reais 0.0 1000.0, oco_alterar_min_s 0.0 60.0,
               oco_cancel_espera_s 0.1 60.0, perda_max_semana 0.0 1e9, perda_max_mes 0.0 1e9,
               colar_entrada_reais 0.0 1e4, noticia_bloqueio_antes_min 0.0 240.0, noticia_bloqueio_depois_min 0.0 240.0,
               vigia_dll_limite_s 15.0 3600.0, perda_maxima_dia_global 0.0 1e9, drawdown_maximo 0.0 1e9;
        inteiro: max_ordens_minuto 1.0 1000.0, oco_max_falhas 1.0 100.0, noticia_bloqueio_estrelas 1.0 3.0,
                 perdas_consecutivas_max 0.0 1000.0, limite_contratos_individual 0.0 1e6, limite_contratos_total 0.0 1e6,
                 livro_de_ofertas 0.0 2.0;
        chave: oco_ligado, manual_ignora_risco, adocao_desktop_manual, ordem_de_fora_aviso, limite_ativo_inclui_flutuante,
               perda_dia_inclui_flutuante, noticia_bloqueio_ligado, vigia_dll_ligado, vigia_dll_relancar;
        ativo: margem_contrato 0.0 1e6 f64, entrada_ini_hhmm 0.0 2359.0 i64, entrada_fim_hhmm 0.0 2359.0 i64,
               teto_contratos 0.0 1e6 i64);

    pub fn adota(&self) -> bool {
        self.adocao_desktop_manual
    }

    /// O resultado do dia (R$, sem as taxas) que fecha tudo no ganho; `None` = a meta desligada.
    pub fn nivel_meta(&self) -> Option<f64> {
        let x = self.capital_alocado * self.meta_liquida_pct / (1.0 - self.ir_pct);
        (x > 0.0).then_some(x)
    }

    /// E o que fecha tudo na perda (negativo).
    pub fn nivel_perda(&self) -> Option<f64> {
        let x = self.capital_alocado * self.pct_liquidacao;
        (x > 0.0).then_some(-x)
    }

    /// O fundo (negativo): a liquidacao da conta.
    pub fn nivel_liquidacao(&self) -> Option<f64> {
        let x = self.capital_alocado * self.pct_liquidacao_total;
        (x > 0.0).then_some(-x)
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn a_plataforma_da_real_day_trade() {
        let a = Ajustes::default();
        assert_eq!((a.nivel_meta(), a.nivel_perda()), (Some(250.0), Some(-200.0)));
    }

    #[test]
    fn muda_por_nome_e_recusa_o_que_nao_presta() {
        let mut a = Ajustes::default();
        a.mudar("meta_liquida_pct", None, 0.04).unwrap();
        assert_eq!(a.nivel_meta(), Some(500.0));
        a.mudar("teto_contratos", Some(Ativo::Bit), 5.0).unwrap();
        assert_eq!(a.teto_contratos, [1000, 800, 5]);
        assert!(a.mudar("teto_contratos", None, 5.0).unwrap_err().contains("ativo"));
        assert!(a.mudar("ir_pct", None, 1.0).is_err());
        assert!(a.mudar("inventado", None, 1.0).is_err());
        assert!(a.mudar("oco_ligado", None, f64::NAN).is_err());
        a.mudar("oco_ligado", None, 0.0).unwrap();
        assert!(!a.oco_ligado);
        assert_eq!(Ajustes::NOMES.len(), 38);
        assert_eq!(a.livro_de_ofertas, 0, "a gravacao das ofertas so' com pedido");
        a.mudar("livro_de_ofertas", None, 2.0).unwrap();
        assert!(a.livro_de_ofertas == 2 && a.mudar("livro_de_ofertas", None, 3.0).is_err());
        assert_eq!(a.ler("teto_contratos", Some(Ativo::Bit)), Some(5.0));
        assert_eq!(a.ler("meta_liquida_pct", None), Some(0.04));
        assert_eq!(a.ler("teto_contratos", None), None);
    }
}
