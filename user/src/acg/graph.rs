//! Bounded, deterministic supersteps. A partial batch never unlocks successors.
extern crate alloc;
use alloc::vec::Vec;

pub const LIMIT: usize = 16;
pub const WIDTH: usize = 4;

#[derive(Debug, PartialEq)]
pub enum Invalid {
    Size,
    Edge,
    Cycle,
    Batch,
}

pub struct Graph {
    pub parents: Vec<u16>,
    height: Vec<u8>,
    all: u16,
}

pub fn nodes(mask: u16) -> impl Iterator<Item = usize> {
    (0..LIMIT).filter(move |i| mask & (1 << i) != 0)
}

impl Graph {
    pub fn new(n: usize, edges: &[(usize, usize)]) -> Result<Self, Invalid> {
        if !(1..=LIMIT).contains(&n) || edges.len() > 32 {
            return Err(Invalid::Size);
        }
        let mut g = Self {
            parents: alloc::vec![0; n],
            height: alloc::vec![1; n],
            all: u16::MAX >> (LIMIT - n),
        };
        for &(a, b) in edges {
            if a >= n || b >= n || a == b || g.parents[b] & (1 << a) != 0 {
                return Err(Invalid::Edge);
            }
            g.parents[b] |= 1 << a;
        }
        let mut done = 0;
        let mut order = Vec::with_capacity(n);
        while done != g.all {
            let round = g.ready(done);
            if round == 0 {
                return Err(Invalid::Cycle);
            }
            order.extend(nodes(round));
            done |= round;
        }
        for i in order.into_iter().rev() {
            for p in nodes(g.parents[i]) {
                g.height[p] = g.height[p].max(g.height[i] + 1);
            }
        }
        Ok(g)
    }
    pub fn height(&self, id: usize) -> u8 {
        self.height[id]
    }
    fn ready(&self, done: u16) -> u16 {
        nodes(self.all & !done)
            .filter(|&i| self.parents[i] & !done == 0)
            .fold(0, |m, i| m | (1 << i))
    }
    pub fn start(&self) -> State<'_> {
        State {
            graph: self,
            committed: 0,
            round: self.ready(0),
            staged: 0,
            step: 0,
        }
    }
}

pub struct State<'a> {
    graph: &'a Graph,
    pub committed: u16,
    pub round: u16,
    pub staged: u16,
    pub step: usize,
}
impl State<'_> {
    pub fn batch(&self, sort: bool) -> Vec<usize> {
        let mut ids: Vec<_> = nodes(self.round & !self.staged).collect();
        if sort {
            ids.sort_unstable_by_key(|&i| (core::cmp::Reverse(self.graph.height[i]), i));
        }
        ids.truncate(WIDTH);
        ids
    }
    pub fn accept(&mut self, succeeded: u16) -> Result<(), Invalid> {
        if succeeded == 0 || succeeded & !(self.round & !self.staged) != 0 {
            return Err(Invalid::Batch);
        }
        self.staged |= succeeded;
        if self.staged == self.round {
            self.committed |= self.round;
            self.staged = 0;
            self.step += 1;
            self.round = self.graph.ready(self.committed);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_invalid() {
        for n in [0, 17] {
            assert!(matches!(Graph::new(n, &[]), Err(Invalid::Size)));
        }
        assert!(matches!(Graph::new(16, &[(0, 1); 33]), Err(Invalid::Size)));
        for e in [&[(0, 0)][..], &[(2, 0)], &[(0, 1), (0, 1)]] {
            assert!(matches!(Graph::new(2, e), Err(Invalid::Edge)));
        }
        assert!(matches!(
            Graph::new(3, &[(1, 2), (2, 1)]),
            Err(Invalid::Cycle)
        ));
    }
    #[test]
    fn strict_five_node_barrier_and_retry() {
        let g = Graph::new(5, &[(0, 1), (0, 2), (1, 3), (2, 4), (3, 4)]).unwrap();
        let mut s = g.start();
        assert_eq!(s.round, 1);
        s.accept(1).unwrap();
        assert_eq!(s.round, 6);
        s.accept(2).unwrap();
        assert_eq!(s.committed, 1);
        assert_eq!(s.batch(false), [2]);
        for m in [0, 2, 8, 12] {
            assert_eq!(s.accept(m), Err(Invalid::Batch));
        }
        for mask in [4, 8, 16] {
            assert_eq!(s.round & !s.staged, mask);
            s.accept(mask).unwrap();
        }
        assert_eq!((s.step, s.committed, s.round), (4, 31, 0));
    }
    #[test]
    fn wide_round_and_stable_heights() {
        let g = Graph::new(16, &[(13, 14), (14, 15), (0, 15)]).unwrap();
        let mut s = g.start();
        assert_eq!(s.batch(true), [13, 0, 1, 2]);
        assert_eq!([g.height(13), g.height(0), g.height(1)], [3, 2, 1]);
        for mask in [15, 240, 3840, 12288] {
            assert_eq!(s.step, 0);
            s.accept(mask).unwrap();
        }
        assert_eq!(s.round, 1 << 14);
        s.accept(1 << 14).unwrap();
        s.accept(1 << 15).unwrap();
        assert_eq!(s.committed, u16::MAX);
    }
}
