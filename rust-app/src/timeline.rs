//! ferramenta de observação: junta os registros dos nós e reconstrói a causalidade.
//! não faz parte do protocolo; os nós continuam usando só o relógio de lamport.

use std::collections::{BTreeMap, HashMap};

use serde::Serialize;

use crate::event::{Event, Kind};

/// acima disso a lista de pares concorrentes é omitida (custo quadrático)
pub const MAX_EVENTS_FOR_PAIRS: usize = 500;

pub type VectorClock = BTreeMap<u32, u64>;

#[derive(Debug, Clone, Serialize)]
pub struct Entry {
    #[serde(flatten)]
    pub evento: Event,
    pub vetor: VectorClock,
}

#[derive(Debug, Clone, Serialize)]
pub struct Timeline {
    pub eventos: Vec<Entry>,
    /// pares (a, b) em que a ordem de lamport põe a antes de b, mas nenhum causou o outro
    pub concorrentes: Option<Vec<[String; 2]>>,
}

/// ordem total do enunciado: (relógio, número do nó)
pub fn total_order(events: &mut [Event]) {
    events.sort_by_key(|e| (e.relogio, e.no));
}

pub fn build(mut events: Vec<Event>) -> Timeline {
    total_order(&mut events);

    // a ordem (relógio, nó) estende a relação aconteceu-antes,
    // então todo envio é visitado antes do seu recebimento
    let mut last: HashMap<u32, VectorClock> = HashMap::new();
    let mut sends: HashMap<(u32, u64, String), VectorClock> = HashMap::new();
    let mut eventos = Vec::with_capacity(events.len());

    for e in events {
        let mut vc = last.get(&e.no).cloned().unwrap_or_default();
        if let Kind::Recebimento {
            de,
            origem,
            incarnacao_origem,
            ..
        } = &e.tipo
        {
            if let Some(remote) = sends.get(&(*de, *incarnacao_origem, origem.clone())) {
                merge(&mut vc, remote);
            }
        }
        *vc.entry(e.no).or_insert(0) += 1;
        if matches!(e.tipo, Kind::Envio { .. }) {
            sends.insert((e.no, e.incarnacao, e.id.clone()), vc.clone());
        }
        last.insert(e.no, vc.clone());
        eventos.push(Entry {
            evento: e,
            vetor: vc,
        });
    }

    let concorrentes = (eventos.len() <= MAX_EVENTS_FOR_PAIRS).then(|| concurrent_pairs(&eventos));
    Timeline {
        eventos,
        concorrentes,
    }
}

pub fn happened_before(a: &VectorClock, b: &VectorClock) -> bool {
    a != b && a.iter().all(|(k, v)| b.get(k).copied().unwrap_or(0) >= *v)
}

pub fn concurrent(a: &VectorClock, b: &VectorClock) -> bool {
    a != b && !happened_before(a, b) && !happened_before(b, a)
}

fn merge(into: &mut VectorClock, other: &VectorClock) {
    for (k, v) in other {
        let slot = into.entry(*k).or_insert(0);
        *slot = (*slot).max(*v);
    }
}

fn concurrent_pairs(entries: &[Entry]) -> Vec<[String; 2]> {
    let mut pairs = Vec::new();
    for (i, a) in entries.iter().enumerate() {
        for b in &entries[i + 1..] {
            if concurrent(&a.vetor, &b.vetor) {
                pairs.push([a.evento.id.clone(), b.evento.id.clone()]);
            }
        }
    }
    pairs
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::node::Node;

    fn ids(t: &Timeline) -> Vec<&str> {
        t.eventos.iter().map(|e| e.evento.id.as_str()).collect()
    }

    fn vc(pairs: &[(u32, u64)]) -> VectorClock {
        pairs.iter().copied().collect()
    }

    #[test]
    fn vector_clock_relations() {
        let a = vc(&[(1, 1)]);
        let b = vc(&[(1, 2), (2, 1)]);
        let c = vc(&[(2, 1)]);
        assert!(happened_before(&a, &b));
        assert!(!happened_before(&b, &a));
        assert!(concurrent(&a, &c));
        assert!(!concurrent(&a, &a));
    }

    #[test]
    fn orders_by_clock_then_node_id() {
        let mut n1 = Node::new(1, 1);
        let mut n2 = Node::new(2, 1);
        let mut events = vec![n2.local_event(None, 0), n1.local_event(None, 0)];
        events.push(n1.local_event(None, 0));
        let t = build(events);
        assert_eq!(ids(&t), ["n1-1", "n2-1", "n1-2"]);
    }

    #[test]
    fn causal_chain_is_not_concurrent_but_isolated_event_is() {
        let mut n1 = Node::new(1, 1);
        let mut n2 = Node::new(2, 1);
        let mut n3 = Node::new(3, 1);

        let a = n1.local_event(None, 0);
        let (send, msg) = n1.send_event(2, None, 0);
        let recv = n2.receive(&msg, 0);
        let lone = n3.local_event(None, 0);
        let lone2 = n3.local_event(None, 0);

        let t = build(vec![
            a.clone(),
            send.clone(),
            recv.clone(),
            lone.clone(),
            lone2.clone(),
        ]);
        let pairs = t.concorrentes.unwrap();
        let has = |x: &Event, y: &Event| {
            pairs
                .iter()
                .any(|p| (p[0] == x.id && p[1] == y.id) || (p[0] == y.id && p[1] == x.id))
        };

        assert!(!has(&a, &recv));
        assert!(!has(&send, &recv));
        assert!(!has(&lone, &lone2));
        assert!(
            has(&lone2, &recv),
            "l=2 do nó 3 não tem relação com a cadeia do nó 1 para o 2"
        );
        assert_eq!(
            t.eventos
                .iter()
                .find(|e| e.evento.id == recv.id)
                .unwrap()
                .vetor,
            vc(&[(1, 2), (2, 1)])
        );
    }

    #[test]
    fn missing_send_does_not_break_reconstruction() {
        let mut n1 = Node::new(1, 1);
        let mut n2 = Node::new(2, 1);
        let (_, msg) = n1.send_event(2, None, 0);
        let recv = n2.receive(&msg, 0);
        let t = build(vec![recv]);
        assert_eq!(t.eventos[0].vetor, vc(&[(2, 1)]));
    }

    #[test]
    fn pairs_are_skipped_for_large_inputs() {
        let mut n = Node::new(1, 1);
        let events = (0..=MAX_EVENTS_FOR_PAIRS)
            .map(|_| n.local_event(None, 0))
            .collect();
        assert!(build(events).concorrentes.is_none());
    }
}
