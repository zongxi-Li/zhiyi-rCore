use super::graph::{Graph, nodes};
use crate::{
    agent_runtime_abi::{FS_CREATE, FS_READ, FS_REMOVE, FS_WRITE, le_u64},
    team_ipc::{invoke, verdict},
    tool::Argument::{Bytes, Number, Text},
};

const RECORD: &[u8] = b"cpu=ready disk=alert network=ready";
const REPORT: &[u8] = b"alerts=disk";

pub struct Workload<'a> {
    pub name: &'a str,
    pub graph: Graph,
    pub batches: Option<alloc::vec::Vec<alloc::vec::Vec<usize>>>,
    files: [u64; 2],
}

fn write_file(file: u64, data: &[u8]) -> Result<(), isize> {
    let ack = invoke(FS_WRITE, 0, &[Number(file), Number(0), Bytes(data)])?;
    if le_u64(&ack, 0) != Some(data.len() as u64) {
        return Err(-5);
    }
    Ok(())
}

fn read_file(file: u64) -> Result<alloc::vec::Vec<u8>, isize> {
    invoke(FS_READ, 0, &[Number(file), Number(0), Number(128)])
}

impl<'a> Workload<'a> {
    pub fn new(name: &'a str) -> Result<Self, isize> {
        let graph = match name {
            "patrol" => Graph::new(
                7,
                &[
                    (0, 1),
                    (0, 2),
                    (0, 3),
                    (1, 4),
                    (2, 4),
                    (3, 5),
                    (4, 5),
                    (5, 6),
                ],
            ),
            // B/C feed G directly. D/E have one more hop through F.
            case if super::profile::controlled(case) || super::profile::adaptive(case) => {
                Graph::new(
                    7,
                    &[
                        (0, 1),
                        (0, 2),
                        (0, 3),
                        (0, 4),
                        (3, 5),
                        (4, 5),
                        (1, 6),
                        (2, 6),
                        (5, 6),
                    ],
                )
            }
            "diamond" => Graph::new(4, &[(0, 1), (0, 2), (1, 3), (2, 3)]),
            "strict" | "failure" | "retry" | "timeout" | "exit" => {
                Graph::new(5, &[(0, 1), (0, 2), (1, 3), (2, 4), (3, 4)])
            }
            "chain" => Graph::new(8, &[(0, 1), (1, 2), (2, 3), (3, 4), (4, 5), (5, 6), (6, 7)]),
            "wide" => Graph::new(
                9,
                &[
                    (0, 1),
                    (0, 2),
                    (0, 3),
                    (0, 4),
                    (0, 5),
                    (0, 6),
                    (5, 7),
                    (6, 7),
                    (1, 8),
                    (2, 8),
                    (3, 8),
                    (4, 8),
                    (7, 8),
                ],
            ),
            _ => return Err(-22),
        }
        .map_err(|_| -22isize)?;
        Ok(Self {
            name,
            graph,
            files: [0; 2],
            batches: None,
        })
    }

    pub fn setup(&mut self) -> Result<(), isize> {
        self.files = [0; 2];
        if self.name == "patrol" {
            for (slot, name) in self.files.iter_mut().zip(["acg.log", "acg.report"]) {
                *slot = le_u64(&invoke(FS_CREATE, 0, &[Text(name)])?, 0).ok_or(-5isize)?;
            }
        }
        Ok(())
    }
    pub fn cleanup(&self) -> Result<(), isize> {
        let mut rc = Ok(());
        for &id in &self.files {
            if id != 0
                && let Err(err) = invoke(FS_REMOVE, 0, &[Number(id)])
            {
                rc = Err(err);
            }
        }
        rc
    }
    pub fn input(&self, id: usize, values: &[u64]) -> u64 {
        nodes(self.graph.parents[id]).fold(0, |mask, p| mask | values[p])
    }
    pub fn units(&self, id: usize) -> u8 {
        match (self.name, id) {
            ("shallow", 2) | ("deep", 3) | ("stall" | "cpu4", 1..=4) => 16,
            _ => 1,
        }
    }
    pub fn execute(&self, id: usize, input: u64) -> Result<u64, isize> {
        if self.name != "patrol" {
            // Repeatable uneven CPU work. Propagate the transitive ancestor mask.
            let mut x = input + 1;
            if self.name == "stall" && id == 1 {
                crate::sleep(20);
            }
            let rounds = if (super::profile::controlled(self.name)
                || super::profile::adaptive(self.name))
                && (1..=4).contains(&id)
            {
                300_000 * usize::from(self.units(id))
            } else {
                2000 * (1 + id % 4)
            };
            for _ in 0..rounds {
                x = core::hint::black_box(x.wrapping_mul(33).wrapping_add(7));
            }
            if matches!(self.name, "strict" | "sleepy") && id == 2 {
                crate::sleep(20);
            }
            return Ok(input | (1 << id));
        }
        let [log, report] = self.files;
        match id {
            0 => {
                write_file(log, RECORD)?;
                Ok(log)
            }
            1..=3 => {
                let field = [b"cpu".as_slice(), b"disk", b"network"][id - 1];
                match verdict(&read_file(input)?, field) {
                    b'!' => Ok(1 << (id - 1)),
                    b'+' => Ok(0),
                    _ => Err(-5),
                }
            }
            4 => Ok(input),
            5 if input == 2 => {
                write_file(report, REPORT)?;
                Ok(report)
            }
            6 if read_file(input)? == REPORT => Ok(2),
            _ => Err(-5),
        }
    }
    pub fn verify(&self, values: &[u64]) -> bool {
        if self.name == "patrol" {
            return values == [self.files[0], 0, 2, 0, 2, self.files[1], 2];
        }
        values
            .iter()
            .enumerate()
            .all(|(i, &value)| value == (self.input(i, values) | (1 << i)))
            && values.last() == Some(&((1 << values.len()) - 1))
    }
}
