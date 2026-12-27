//! Resolve the trusted Guest registry, sharing prerequisites across branches.
extern crate alloc;
use alloc::vec::Vec;

#[derive(Debug, PartialEq)]
pub enum PlanError {
    Missing,
    Cycle,
    Budget,
}

pub fn resolve<T: Copy + Eq + 'static>(
    goal: T,
    budget: usize,
    inputs: impl Fn(T) -> Option<&'static [T]>,
) -> Result<Vec<T>, PlanError> {
    fn visit<T: Copy + Eq + 'static>(
        node: T,
        budget: usize,
        inputs: &impl Fn(T) -> Option<&'static [T]>,
        active: &mut Vec<T>,
        ready: &mut Vec<T>,
    ) -> Result<(), PlanError> {
        if ready.contains(&node) {
            return Ok(());
        }
        if active.contains(&node) {
            return Err(PlanError::Cycle);
        }
        if active.len() + ready.len() >= budget {
            return Err(PlanError::Budget);
        }
        active.push(node);
        for &parent in inputs(node).ok_or(PlanError::Missing)? {
            visit(parent, budget, inputs, active, ready)?;
        }
        active.pop();
        ready.push(node);
        Ok(())
    }
    let mut ready = Vec::new();
    visit(goal, budget, &inputs, &mut Vec::new(), &mut ready)?;
    Ok(ready)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn graph(id: u8) -> Option<&'static [u8]> {
        match id {
            0 => Some(&[]),
            1 | 2 => Some(&[0]),
            3 => Some(&[1, 2]),
            4 => Some(&[5]),
            5 => Some(&[4]),
            _ => None,
        }
    }
    #[test]
    fn diamond_runs_shared_node_once() {
        assert_eq!(resolve(3, 4, graph), Ok(vec![0, 1, 2, 3]));
    }
    #[test]
    fn malformed_or_oversized_graphs_are_rejected() {
        assert_eq!(resolve(4, 4, graph), Err(PlanError::Cycle));
        assert_eq!(resolve(6, 4, graph), Err(PlanError::Missing));
        assert_eq!(resolve(3, 3, graph), Err(PlanError::Budget));
    }
}
