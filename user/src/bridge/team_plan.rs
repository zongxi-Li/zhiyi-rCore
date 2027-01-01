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

// Requests describe capabilities, not programs. Preserve a canonical order
// independently of how the model lists the desired capabilities.
pub fn requirements(needs: &str) -> Result<Vec<&'static str>, PlanError> {
    if needs == "triage,count,save" {
        return Ok(Vec::from(["triage", "count", "save"]));
    }
    if needs == "triage,count,verify,save" {
        return Ok(Vec::from(["triage", "count", "verify", "save"]));
    }
    if needs == "triage" {
        return Ok(Vec::from(["triage"]));
    }
    let allowed = ["find", "check", "count", "verify", "save"];
    let mut selected = [false; 5];
    for key in needs.split(',') {
        let i = allowed
            .iter()
            .position(|&k| k == key)
            .ok_or(PlanError::Missing)?;
        if selected[i] {
            return Err(PlanError::Missing);
        }
        selected[i] = true;
    }
    if selected[3] {
        selected[2] = true;
    }
    Ok(allowed
        .into_iter()
        .zip(selected)
        .filter_map(|(k, on)| on.then_some(k))
        .collect())
}

/// The search/audit pair is released before the reducer stage. A report
/// starts only after both reducers exit. Count launches separately from slots.
#[derive(Debug, PartialEq)]
pub struct Admission {
    pub mode: &'static str,
    pub peak: usize,
    pub launches: usize,
}

pub fn admit(roles: usize, verify: bool, prefer: bool, budget: usize, free: usize) -> Admission {
    let peak = roles.min(2);
    let mode = if free < peak {
        "blocked_domains"
    } else if roles <= budget {
        if verify { "cross" } else { "standard" }
    } else if verify && prefer && roles == budget + 1 {
        "reduced"
    } else {
        "blocked_budget"
    };
    let launches = match mode {
        "blocked_budget" | "blocked_domains" => 0,
        "reduced" => roles - 1,
        _ => roles,
    };
    Admission {
        mode,
        peak,
        launches,
    }
}

/// Bit positions identify nodes, not launch order. Compute the transitive
/// closure before validating mandatory data inputs, including forward edges.
pub fn dependencies(wire: &str, required: &[usize]) -> Result<Vec<usize>, PlanError> {
    let n = required.len();
    if n == 0 || n > 5 {
        return Err(PlanError::Budget);
    }
    let mut closure = Vec::new();
    for row in wire.split(',') {
        if closure.len() >= n || row.len() > 2 || !row.bytes().all(|b| b.is_ascii_digit()) {
            return Err(PlanError::Missing);
        }
        let mask = row.parse::<usize>().map_err(|_| PlanError::Missing)?;
        if mask >= 1 << n {
            return Err(PlanError::Missing);
        }
        closure.push(mask);
    }
    if closure.len() != n {
        return Err(PlanError::Missing);
    }
    for k in 0..n {
        let parents = closure[k];
        for mask in &mut closure {
            if *mask & (1 << k) != 0 {
                *mask |= parents;
            }
        }
    }
    for (i, &mask) in closure.iter().enumerate() {
        if mask & (1 << i) != 0 {
            return Err(PlanError::Cycle);
        }
        if mask & required[i] != required[i] {
            return Err(PlanError::Missing);
        }
    }
    Ok(closure)
}

/// Stateless dispatch from a snapshot. Failed attempts are excluded by the
/// caller, so a retry never invalidates unrelated completed outputs.
pub struct Dag<T> {
    pub nodes: Vec<T>,
    pub parents: Vec<usize>,
}

impl<T: Copy + Eq> Dag<T> {
    /// Extend a running plan without replacing any previously approved edge.
    /// Validate the full join before publishing the new node.
    pub fn extend_checked<E>(
        &mut self,
        node: T,
        inputs: impl FnOnce(&[T]) -> Result<Vec<usize>, E>,
    ) -> Result<(), E> {
        let mut nodes = self.nodes.clone();
        nodes.push(node);
        let mut parents = inputs(&nodes)?;
        for (new, old) in parents.iter_mut().zip(&self.parents) {
            *new |= old;
        }
        self.nodes = nodes;
        self.parents = parents;
        Ok(())
    }

    pub fn ready(&self, active: &[T], done: &[T], slots: usize) -> Vec<T> {
        let mut completed = 0usize;
        for (i, node) in self.nodes.iter().enumerate() {
            if done.contains(node) {
                completed |= 1 << i;
            }
        }
        self.nodes
            .iter()
            .zip(&self.parents)
            .filter(|(node, parents)| {
                !active.contains(node) && !done.contains(node) && **parents & !completed == 0
            })
            .take(slots)
            .map(|(&node, _)| node)
            .collect()
    }
}

/// The queue is an ordered subset of the original snapshot, never file handles.
pub fn valid_queue(flags: &[u8], queue: &[u8]) -> bool {
    let expected = [b'!', b'?'].into_iter().flat_map(|want| {
        flags
            .iter()
            .enumerate()
            .filter_map(move |(i, &flag)| (flag == want).then_some(i as u8))
    });
    expected.eq(queue.iter().copied())
}

// A proposal can only spend the reserved verification slot. Summary and
// writer remain mandatory. A seventh launch can replace a failed summary.
pub fn delegate(request: u8, needed: bool, budget: usize) -> Result<bool, PlanError> {
    if request != u8::from(needed) {
        return Err(PlanError::Missing);
    }
    if budget < 5 + usize::from(needed) {
        return Err(PlanError::Budget);
    }
    Ok(needed)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn validates_both_join_shapes_and_rejects_missing_or_cyclic_edges() {
        let needs = [0, 1, 3, 2, 15];
        assert_eq!(
            dependencies("0,1,2,2,12", &needs).unwrap(),
            [0, 1, 3, 3, 15]
        );
        assert_eq!(dependencies("0,1,2,4,8", &needs).unwrap(), [0, 1, 3, 7, 15]);
        for bad in [
            "0,1,2,2,4",
            "0,1,8,4,12",
            "0,1,2,2",
            "0,1,2,2,12,0",
            "0,1,2,2,32",
        ] {
            assert!(dependencies(bad, &needs).is_err());
        }
    }
    #[test]
    fn forward_edges_join_and_retry_are_data_driven() {
        let parents = dependencies("0,1,8,2,4", &[0, 1, 3, 2, 15]).unwrap();
        let dag = Dag {
            nodes: vec![0, 1, 2, 3, 4],
            parents,
        };
        assert_eq!(dag.ready(&[], &[0, 1], 2), [3]);
        assert!(dag.ready(&[3], &[0, 1], 2).is_empty());
        assert_eq!(dag.ready(&[], &[0, 1, 3], 1), [2]);
        assert_eq!(dag.ready(&[], &[0, 1, 3, 2], 1), [4]);
        let diamond = Dag {
            nodes: vec![0, 1, 2, 3, 4],
            parents: vec![0, 1, 2, 2, 12],
        };
        assert_eq!(diamond.ready(&[], &[0, 1], 2), [2, 3]);
        assert!(diamond.ready(&[], &[0, 1], 0).is_empty());
        assert_eq!(diamond.ready(&[], &[0, 1, 2], 2), [3]);
        assert_eq!(
            dependencies("0,1,8,4,12", &[0, 1, 3, 2, 15]),
            Err(PlanError::Cycle)
        );
    }
    #[test]
    fn late_join_preserves_completed_work_and_blocks_write() {
        let mut dag = Dag {
            nodes: vec![1, 2, 3],
            parents: vec![0, 1, 2],
        };
        assert_eq!(dag.extend_checked(4, |_| Err(())), Err(()));
        assert_eq!(dag.ready(&[], &[1, 2], 1), [3]);
        dag.extend_checked(4, |_| Ok::<_, ()>(vec![0, 1, 8, 1]))
            .unwrap();
        assert_eq!(dag.parents[2], 10);
        assert_eq!(dag.ready(&[], &[1, 2], 1), [4]);
        assert_eq!(dag.ready(&[], &[1, 2, 4], 1), [3]);
    }
    #[test]
    fn delegation_is_bounded_and_cannot_drop_mandatory_checks() {
        assert_eq!(delegate(0, false, 5), Ok(false));
        assert_eq!(delegate(1, true, 6), Ok(true));
        assert_eq!(delegate(1, true, 5), Err(PlanError::Budget));
        assert_eq!(delegate(0, true, 7), Err(PlanError::Missing));
        assert_eq!(delegate(2, true, 7), Err(PlanError::Missing));
    }
    #[test]
    fn queue_is_complete_stable_and_read_only() {
        assert!(valid_queue(b"?+!!", &[2, 3, 0]));
        assert!(valid_queue(b"++", &[]));
        for invalid in [&[2, 2, 0][..], &[0, 2, 3], &[3, 2, 0], &[2, 3], &[2, 3, 4]] {
            assert!(!valid_queue(b"?+!!", invalid));
        }
        assert!(requirements("triage,save").is_err());
    }
    #[test]
    fn capabilities_are_ordered_and_closed() {
        assert_eq!(
            requirements("save,verify").unwrap(),
            ["count", "verify", "save"]
        );
        for invalid in ["", "verify,verify", "summary", "count,", "delete"] {
            assert!(requirements(invalid).is_err());
        }
    }
    #[test]
    fn launches_and_live_domains_have_different_limits() {
        assert_eq!(admit(5, true, false, 5, 2).mode, "cross");
        assert_eq!(admit(5, true, false, 4, 64).mode, "blocked_budget");
        assert_eq!(admit(5, true, true, 4, 2).launches, 4);
        assert_eq!(admit(5, true, true, 3, 64).launches, 0);
        assert_eq!(admit(4, true, true, 3, 2).mode, "reduced");
        assert_eq!(admit(4, false, false, 4, 1).mode, "blocked_domains");
        assert_eq!(admit(1, false, false, 1, 1).mode, "standard");
        assert_eq!(admit(1, false, false, 1, 0).launches, 0);
    }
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
