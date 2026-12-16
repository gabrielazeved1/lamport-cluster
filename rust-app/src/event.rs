use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
    pub id: String,
    pub no: u32,
    /// identifica a execução do processo; um nó reiniciado volta com outro valor
    pub incarnacao: u64,
    pub relogio: u64,
    #[serde(flatten)]
    pub tipo: Kind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotulo: Option<String>,
    /// hora física, só para comparar com a ordem lógica
    pub hora_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "tipo", rename_all = "snake_case")]
pub enum Kind {
    Local,
    Envio {
        para: u32,
    },
    Recebimento {
        de: u32,
        origem: String,
        incarnacao_origem: u64,
        relogio_recebido: u64,
    },
}

/// corpo de POST /interno/mensagem
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Message {
    pub de: u32,
    pub incarnacao: u64,
    pub evento: String,
    pub relogio: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotulo: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn kind_is_flattened_into_the_event() {
        let e = Event {
            id: "n1-2".into(),
            no: 1,
            incarnacao: 9,
            relogio: 2,
            tipo: Kind::Envio { para: 2 },
            rotulo: None,
            hora_ms: 0,
        };
        let v = serde_json::to_value(&e).unwrap();
        assert_eq!(v["tipo"], json!("envio"));
        assert_eq!(v["para"], json!(2));
        assert!(v.get("rotulo").is_none());
        assert_eq!(serde_json::from_value::<Event>(v).unwrap(), e);
    }
}
