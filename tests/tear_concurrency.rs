//! Tear pass 3: concurrency model at agent scale.
//!
//! Each generated case derives a per-agent script (adds, resolves of own
//! and other agents' cuts, one unknown-id resolve) from a seed, then runs
//! 30 agent threads against the real binary on one shared store, released
//! simultaneously by a barrier. Invariants are checked on process exits,
//! the raw log lines, and the final list -- never on interleaving order.

use std::collections::HashMap;
use std::collections::HashSet;
use std::process::Command;
use std::process::Stdio;
use std::sync::Arc;
use std::sync::Barrier;

use papercuts::Severity;
use papercuts::compute_id;
use serde_json::Value;
use serde_json::json;
use tear_pbt::prelude::*;
use tempfile::TempDir;

const NOW_ENV: &str = "2026-07-09T18:30:00.123456Z";
const NOW_TS: &str = "2026-07-09T18:30:00.123Z";
const AGENTS: usize = 30;

struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        self.0 >> 33
    }
}

#[derive(Clone, Debug)]
enum Op {
    Add { text: String, id: String },
    Resolve { id: String },
    ResolveUnknown,
}

#[derive(Clone, Debug)]
struct Outcome {
    op: Op,
    exit: i32,
}

fn agent_name(index: usize) -> String {
    format!("agent-{index}")
}

fn add_text(seed: u32, agent: usize, slot: usize) -> String {
    format!("seed{seed} agent{agent} add{slot}")
}

fn add_id(seed: u32, agent: usize, slot: usize) -> String {
    compute_id(
        NOW_TS,
        &agent_name(agent),
        &add_text(seed, agent, slot),
        Severity::Minor,
        &[],
    )
}

fn scripts_for_seed(seed: u32) -> Vec<Vec<Op>> {
    // Phase 1: every agent has 1..=3 adds (texts/ids are predictable, which
    // is what lets resolve ops target cuts that may not have landed yet).
    let mut adds: Vec<Vec<(String, String)>> = Vec::with_capacity(AGENTS);
    for agent in 0..AGENTS {
        let mut rng =
            Lcg((seed as u64) ^ (0x9E37_79B9_7F4A_7C15u64.wrapping_mul((agent + 1) as u64)));
        let count = 1 + (rng.next() % 3) as usize;
        let agent_adds = (0..count)
            .map(|slot| (add_text(seed, agent, slot), add_id(seed, agent, slot)))
            .collect();
        adds.push(agent_adds);
    }
    // Phase 2: per-agent op scripts derived from independent streams.
    (0..AGENTS)
        .map(|agent| {
            let mut rng = Lcg(((seed as u64) ^ 0xA076_1D64_78BD_642F)
                .wrapping_add((agent as u64).wrapping_mul(0xE703_7ED1_A0B4_28DB)));
            let ops = 1 + (rng.next() % 4) as usize;
            let mut script: Vec<Op> = Vec::new();
            let mut own_used = 0usize;
            for _ in 0..ops {
                match rng.next() % 10 {
                    0..=6 => {
                        let slot = own_used.min(adds[agent].len() - 1);
                        own_used += 1;
                        let (text, id) = &adds[agent][slot];
                        script.push(Op::Add {
                            text: text.clone(),
                            id: id.clone(),
                        });
                    }
                    7 => {
                        let slot = (rng.next() as usize) % adds[agent].len();
                        script.push(Op::Resolve {
                            id: adds[agent][slot].1.clone(),
                        });
                    }
                    8 => {
                        let other = (agent + 1 + (rng.next() as usize) % (AGENTS - 1)) % AGENTS;
                        script.push(Op::Resolve {
                            id: adds[other][0].1.clone(),
                        });
                    }
                    _ => script.push(Op::ResolveUnknown),
                }
            }
            script
        })
        .collect()
}

fn run_op(binary: &std::path::Path, log: &std::path::Path, agent: usize, op: &Op) -> Outcome {
    let mut command = Command::new(binary);
    command
        .arg("--file")
        .arg(log)
        .env("PAPERCUTS_NOW", NOW_ENV)
        .env_remove("PAPERCUTS_FILE")
        .env_remove("PAPERCUTS_DATA_DIR")
        .env_remove("XDG_DATA_HOME")
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    match op {
        Op::Add { text, .. } => {
            command
                .arg("add")
                .arg(text)
                .arg("--agent")
                .arg(agent_name(agent));
        }
        Op::Resolve { id } => {
            command
                .arg("resolve")
                .arg(id)
                .arg("--agent")
                .arg(agent_name(agent));
        }
        Op::ResolveUnknown => {
            command
                .arg("resolve")
                .arg("pc_deadbeef0000")
                .arg("--agent")
                .arg(agent_name(agent));
        }
    }
    let status = command.status().unwrap();
    Outcome {
        op: op.clone(),
        exit: status.code().unwrap_or(-1),
    }
}

#[tear_pbt::test(runs = 12)]
fn thirty_agents_concurrent_add_resolve_never_lose_or_double_apply() {
    let seeds = r#gen::u32_range(0..=u32::MAX);
    property(seeds, |_cx, seed| {
        let temp = TempDir::new().unwrap();
        let log = temp.path().join("cuts.jsonl");
        let binary = assert_cmd::cargo::cargo_bin("papercuts");
        let scripts = scripts_for_seed(seed);
        let barrier = Arc::new(Barrier::new(AGENTS));
        let outcomes: Vec<Vec<Outcome>> = std::thread::scope(|scope| {
            let mut handles = Vec::new();
            for (agent, script) in scripts.iter().enumerate() {
                let barrier = Arc::clone(&barrier);
                let binary = binary.clone();
                let log = log.clone();
                handles.push(scope.spawn(move || {
                    barrier.wait();
                    script
                        .iter()
                        .map(|op| run_op(&binary, &log, agent, op))
                        .collect::<Vec<_>>()
                }));
            }
            handles
                .into_iter()
                .map(|handle| handle.join().unwrap())
                .collect()
        });

        let flat: Vec<&Outcome> = outcomes.iter().flat_map(|ops| ops.iter()).collect();
        for outcome in &flat {
            match &outcome.op {
                Op::Add { .. } => prop_assert_eq!(
                    outcome.exit,
                    0,
                    "add must succeed under concurrency: {:?}",
                    outcome.op
                ),
                Op::ResolveUnknown => {
                    prop_assert_eq!(outcome.exit, 66, "unknown id resolve must be not_found")
                }
                Op::Resolve { .. } => prop_assert!(
                    outcome.exit == 0 || outcome.exit == 66,
                    "resolve exit {} for {:?}",
                    outcome.exit,
                    outcome.op
                ),
            }
        }

        let successful_adds: HashMap<String, String> = flat
            .iter()
            .filter(|outcome| matches!(outcome.op, Op::Add { .. }) && outcome.exit == 0)
            .map(|outcome| match &outcome.op {
                Op::Add { text, id } => (id.clone(), text.clone()),
                _ => unreachable!(),
            })
            .collect();
        // Adds for the same text+agent+ts are idempotent, so distinct
        // scripted adds may repeat an id within one agent's script; the
        // store must contain each such id exactly once.
        let mut successful_resolves: HashSet<String> = HashSet::new();
        for outcome in &flat {
            if let Op::Resolve { id } = &outcome.op
                && outcome.exit == 0
            {
                successful_resolves.insert(id.clone());
            }
        }

        let raw = std::fs::read_to_string(&log).unwrap_or_default();
        prop_assert!(
            raw.is_empty() || raw.ends_with('\n'),
            "log must end newline-terminated under concurrency"
        );
        let mut cut_ids: HashSet<String> = HashSet::new();
        let mut resolve_counts: HashMap<String, usize> = HashMap::new();
        for line in raw.lines() {
            let value: Value = serde_json::from_str(line)
                .unwrap_or_else(|_| panic!("corrupt log line under concurrency: {line}"));
            match value["kind"].as_str() {
                Some("cut") => {
                    let id = value["id"].as_str().unwrap().to_string();
                    let text = value["text"].as_str().unwrap().to_string();
                    prop_assert_eq!(
                        successful_adds.get(&id),
                        Some(&text),
                        "stored cut text for {id}"
                    );
                    prop_assert!(cut_ids.insert(id), "duplicate cut in log");
                }
                Some("resolve") => {
                    *resolve_counts
                        .entry(value["id"].as_str().unwrap().to_string())
                        .or_default() += 1;
                }
                other => prop_assert!(false, "unexpected event kind {other:?}"),
            }
        }
        for (id, count) in &resolve_counts {
            prop_assert_eq!(*count, 1, "duplicate resolve events for {id}");
            prop_assert!(
                successful_resolves.contains(id),
                "resolve event without a successful resolve for {id}"
            );
        }
        prop_assert_eq!(
            cut_ids.len(),
            successful_adds.len(),
            "seed {seed}: stored cuts != successful distinct adds"
        );

        let mut list_command = Command::new(&binary);
        let list_output = list_command
            .arg("--file")
            .arg(&log)
            .env("PAPERCUTS_NOW", NOW_ENV)
            .args(["list", "--status", "all", "--limit", "10000"])
            .output()
            .unwrap();
        prop_assert!(list_output.status.success(), "final list must succeed");
        let listed: Value = serde_json::from_slice(&list_output.stdout).unwrap();
        prop_assert_eq!(
            listed["data"]["count"],
            json!(successful_adds.len()),
            "seed {seed}: list count"
        );
        for item in listed["data"]["items"].as_array().unwrap() {
            let id = item["id"].as_str().unwrap();
            let want_resolved = successful_resolves.contains(id);
            prop_assert_eq!(
                item["status"],
                if want_resolved { "resolved" } else { "open" },
                "final status for {id} (seed {seed})"
            );
        }
    })
    .check();
}
