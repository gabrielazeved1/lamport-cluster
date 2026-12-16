use std::collections::VecDeque;

use crate::clock::LamportClock;
use crate::event::{Event, Kind, Message};

pub const MAX_EVENTS: usize = 10_000;

/// estado de um nó; não faz i/o, quem chama decide como proteger e transportar
#[derive(Debug)]
pub struct Node {
    id: u32,
    incarnation: u64,
    clock: LamportClock,
    seq: u64,
    log: VecDeque<Event>,
    dropped: u64,
}

impl Node {
    pub fn new(id: u32, incarnation: u64) -> Self {
        Self {
            id,
            incarnation,
            clock: LamportClock::new(),
            seq: 0,
            log: VecDeque::new(),
            dropped: 0,
        }
    }

    pub fn id(&self) -> u32 {
        self.id
    }

    pub fn incarnation(&self) -> u64 {
        self.incarnation
    }

    pub fn clock(&self) -> u64 {
        self.clock.now()
    }

    pub fn dropped(&self) -> u64 {
        self.dropped
    }

    pub fn log(&self) -> impl ExactSizeIterator<Item = &Event> {
        self.log.iter()
    }

    pub fn local_event(&mut self, label: Option<String>, now_ms: u64) -> Event {
        let relogio = self.clock.tick();
        self.record(relogio, Kind::Local, label, now_ms)
    }

    /// registra o envio e devolve a mensagem já carimbada
    pub fn send_event(&mut self, to: u32, label: Option<String>, now_ms: u64) -> (Event, Message) {
        let relogio = self.clock.tick();
        let event = self.record(relogio, Kind::Envio { para: to }, label.clone(), now_ms);
        let msg = Message {
            de: self.id,
            incarnacao: self.incarnation,
            evento: event.id.clone(),
            relogio,
            rotulo: label,
        };
        (event, msg)
    }

    pub fn receive(&mut self, msg: &Message, now_ms: u64) -> Event {
        let relogio = self.clock.receive(msg.relogio);
        let kind = Kind::Recebimento {
            de: msg.de,
            origem: msg.evento.clone(),
            incarnacao_origem: msg.incarnacao,
            relogio_recebido: msg.relogio,
        };
        self.record(relogio, kind, msg.rotulo.clone(), now_ms)
    }

    fn record(&mut self, relogio: u64, tipo: Kind, rotulo: Option<String>, hora_ms: u64) -> Event {
        self.seq += 1;
        let event = Event {
            id: format!("n{}-{}", self.id, self.seq),
            no: self.id,
            incarnacao: self.incarnation,
            relogio,
            tipo,
            rotulo,
            hora_ms,
        };
        if self.log.len() == MAX_EVENTS {
            self.log.pop_front();
            self.dropped += 1;
        }
        self.log.push_back(event.clone());
        event
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_event_ticks_and_is_logged() {
        let mut n = Node::new(1, 7);
        let e = n.local_event(Some("a".into()), 100);
        assert_eq!(e.relogio, 1);
        assert_eq!(e.id, "n1-1");
        assert_eq!(e.tipo, Kind::Local);
        assert_eq!(n.log().count(), 1);
    }

    #[test]
    fn send_stamps_the_message_with_the_send_clock() {
        let mut n = Node::new(1, 7);
        n.local_event(None, 0);
        let (e, m) = n.send_event(2, Some("oi".into()), 0);
        assert_eq!(e.relogio, 2);
        assert_eq!(m.relogio, 2);
        assert_eq!(m.evento, e.id);
        assert_eq!(m.de, 1);
        assert_eq!(m.incarnacao, 7);
    }

    #[test]
    fn receive_links_back_to_the_send_event() {
        let mut a = Node::new(1, 7);
        let mut b = Node::new(2, 8);
        let (send, msg) = a.send_event(2, None, 0);
        let recv = b.receive(&msg, 0);
        assert_eq!(recv.relogio, 2);
        match recv.tipo {
            Kind::Recebimento {
                de,
                origem,
                relogio_recebido,
                ..
            } => {
                assert_eq!(de, 1);
                assert_eq!(origem, send.id);
                assert_eq!(relogio_recebido, 1);
            }
            other => panic!("tipo inesperado: {other:?}"),
        }
    }

    #[test]
    fn clock_is_strictly_increasing_inside_a_node() {
        let mut a = Node::new(1, 1);
        let mut b = Node::new(2, 1);
        for _ in 0..5 {
            b.local_event(None, 0);
        }
        let (_, m) = b.send_event(1, None, 0);
        a.local_event(None, 0);
        a.receive(&m, 0);
        a.local_event(None, 0);
        let clocks: Vec<u64> = a.log().map(|e| e.relogio).collect();
        assert!(clocks.windows(2).all(|w| w[0] < w[1]), "{clocks:?}");
    }

    #[test]
    fn log_is_bounded() {
        let mut n = Node::new(1, 1);
        for _ in 0..MAX_EVENTS + 3 {
            n.local_event(None, 0);
        }
        assert_eq!(n.log().len(), MAX_EVENTS);
        assert_eq!(n.dropped(), 3);
        assert_eq!(n.log().next().unwrap().relogio, 4);
    }
}
