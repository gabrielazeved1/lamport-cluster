#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct LamportClock {
    time: u64,
}

impl LamportClock {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn now(&self) -> u64 {
        self.time
    }

    /// evento local ou envio de mensagem
    pub fn tick(&mut self) -> u64 {
        self.time += 1;
        self.time
    }

    /// recebimento: max(local, remoto) + 1
    pub fn receive(&mut self, remote: u64) -> u64 {
        self.time = self.time.max(remote) + 1;
        self.time
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starts_at_zero() {
        assert_eq!(LamportClock::new().now(), 0);
    }

    #[test]
    fn tick_increments_by_one() {
        let mut c = LamportClock::new();
        assert_eq!(c.tick(), 1);
        assert_eq!(c.tick(), 2);
    }

    #[test]
    fn receive_jumps_past_a_larger_remote_clock() {
        let mut c = LamportClock::new();
        assert_eq!(c.receive(7), 8);
    }

    #[test]
    fn receive_still_advances_when_remote_is_behind() {
        let mut c = LamportClock::new();
        for _ in 0..5 {
            c.tick();
        }
        assert_eq!(c.receive(2), 6);
    }

    #[test]
    fn example_from_the_assignment() {
        let mut n1 = LamportClock::new();
        let mut n2 = LamportClock::new();
        assert_eq!(n1.tick(), 1);
        let sent = n1.tick();
        assert_eq!(sent, 2);
        assert_eq!(n2.receive(sent), 3);
    }
}
