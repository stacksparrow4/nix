use std::collections::{HashMap, HashSet};

use rai_protocol::{CostEntry, Node, NodeId};

#[derive(Default)]
pub struct Costs {
    entries: HashMap<NodeId, CostEntry>,
    roots: HashMap<NodeId, HashSet<NodeId>>,
    trees: HashMap<NodeId, HashSet<NodeId>>,
}

impl Costs {
    pub fn observe(&mut self, node: &Node) {
        self.insert(CostEntry {
            id: node.id.clone(),
            exchange_root_id: node.exchange_root_id.clone(),
            spawned_by_turn: node.spawned_by.as_ref().map(|s| s.turn_id.clone()),
            cost: node
                .turn()
                .and_then(|t| t.message.usage())
                .map_or(0.0, |u| u.cost.total),
        });
    }

    pub fn merge(&mut self, entry: CostEntry) {
        self.insert(entry);
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.roots.clear();
        self.trees.clear();
    }

    pub fn sum(&self, path: &[Node]) -> f64 {
        let mut seen: HashSet<&str> = HashSet::new();
        let mut frontier: Vec<&str> = Vec::new();
        let mut total = 0.0;
        for node in path {
            if seen.insert(node.id.as_str()) {
                total += node
                    .turn()
                    .and_then(|t| t.message.usage())
                    .map_or(0.0, |u| u.cost.total);
                frontier.push(node.id.as_str());
            }
        }
        while let Some(turn) = frontier.pop() {
            let Some(roots) = self.roots.get(turn) else {
                continue;
            };
            for root in roots {
                if !seen.insert(root.as_str()) {
                    continue;
                }
                let Some(tree) = self.trees.get(root) else {
                    continue;
                };
                for id in tree {
                    if seen.insert(id.as_str()) {
                        total += self.entries.get(id).map_or(0.0, |e| e.cost);
                        frontier.push(id.as_str());
                    }
                }
            }
        }
        total
    }

    fn insert(&mut self, entry: CostEntry) {
        if let Some(turn) = &entry.spawned_by_turn {
            self.roots
                .entry(turn.clone())
                .or_default()
                .insert(entry.id.clone());
        }
        self.trees
            .entry(entry.exchange_root_id.clone())
            .or_default()
            .insert(entry.id.clone());
        self.entries.insert(entry.id.clone(), entry);
    }
}
