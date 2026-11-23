use std::collections::BTreeSet;

use serde_json::json;

use crate::{AssistError, Assistant, Priority};

/// Lines apart two findings may be and still be about the same code.
const NEARBY_LINES: u32 = 5;

/// An agent finding, as merging sees it.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[non_exhaustive]
pub struct FindingBrief {
    /// The finding's id, which merging answers with.
    pub id: String,
    /// The agent that reported it, by name.
    pub agent: String,
    /// The file, relative to the repository root.
    pub path: String,
    /// The line on the head side.
    pub line: u32,
    /// The finding as the agent wrote it.
    pub body: String,
}

impl FindingBrief {
    /// Finding `id` by `agent` on `line` of `path`.
    pub fn new(
        id: impl Into<String>,
        agent: impl Into<String>,
        path: impl Into<String>,
        line: u32,
        body: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            agent: agent.into(),
            path: path.into(),
            line,
            body: body.into(),
        }
    }
}

/// Groups of findings that could be duplicates, as indexes into `findings`: from more
/// than one agent, on the same file, within a few lines of each other. Only these are
/// ever merged, whatever a model says, so a reworded finding can't hide another.
pub fn candidate_groups(findings: &[FindingBrief]) -> Vec<Vec<usize>> {
    let mut parent: Vec<usize> = (0..findings.len()).collect();
    fn find(parent: &mut [usize], ix: usize) -> usize {
        let mut root = ix;
        while parent[root] != root {
            root = parent[root];
        }
        parent[ix] = root;
        root
    }
    for a in 0..findings.len() {
        for b in a + 1..findings.len() {
            let (x, y) = (&findings[a], &findings[b]);
            if x.path == y.path && x.agent != y.agent && x.line.abs_diff(y.line) <= NEARBY_LINES {
                let (ra, rb) = (find(&mut parent, a), find(&mut parent, b));
                parent[ra] = rb;
            }
        }
    }
    let mut groups: std::collections::BTreeMap<usize, Vec<usize>> = Default::default();
    for ix in 0..findings.len() {
        let root = find(&mut parent, ix);
        groups.entry(root).or_default().push(ix);
    }
    let mut groups: Vec<Vec<usize>> = groups
        .into_values()
        .filter(|group| group.len() > 1)
        .collect();
    groups.sort();
    groups
}

/// Groups of finding ids that describe the same problem, each listed with the one to
/// keep first. ChatGPT judges only the [`candidate_groups`]; ids it invents or moves
/// across groups are ignored.
pub fn merge_duplicates(
    assistant: &Assistant,
    findings: &[FindingBrief],
) -> Result<Vec<Vec<String>>, AssistError> {
    let mut merged = Vec::new();
    for group in candidate_groups(findings) {
        let members: Vec<&FindingBrief> = group.iter().map(|ix| &findings[*ix]).collect();
        let allowed: BTreeSet<&str> = members.iter().map(|finding| finding.id.as_str()).collect();
        let answer = assistant.ask_json(
            Priority::Background,
            "These code review findings come from different agents and point at nearby lines of one file. Group the ones that describe the same underlying problem. Put the clearest, most complete finding first in each group. Leave out findings that stand alone. Shape: {\"groups\": [[\"id\", \"id\"]]}",
            &json!({ "findings": members }),
        )?;
        let mut used: BTreeSet<String> = BTreeSet::new();
        for ids in answer["groups"].as_array().into_iter().flatten() {
            let ids: Vec<String> = ids
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|id| id.as_str())
                .filter(|id| allowed.contains(id) && !used.contains(*id))
                .map(str::to_string)
                .collect();
            if ids.len() > 1 {
                used.extend(ids.iter().cloned());
                merged.push(ids);
            }
        }
    }
    Ok(merged)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::assistant;

    fn finding(id: &str, agent: &str, path: &str, line: u32) -> FindingBrief {
        FindingBrief::new(id, agent, path, line, format!("problem {id}"))
    }

    #[test]
    fn only_nearby_findings_by_different_agents_are_candidates() {
        let findings = [
            finding("a", "Claude Code", "hunk.rs", 31),
            finding("b", "Codex", "hunk.rs", 33),
            finding("c", "Codex", "hunk.rs", 90),
            finding("d", "Claude Code", "render.rs", 31),
            finding("e", "Claude Code", "hunk.rs", 34),
        ];
        assert_eq!(candidate_groups(&findings), vec![vec![0, 1, 4]]);
    }

    #[test]
    fn the_model_can_only_merge_within_a_candidate_group() {
        let (assistant, _) = assistant(|_| r#"{"groups": [["b", "a", "zzz"], ["c", "e"]]}"#.into());
        let findings = [
            finding("a", "Claude Code", "hunk.rs", 31),
            finding("b", "Codex", "hunk.rs", 33),
            finding("c", "Codex", "render.rs", 2),
            finding("e", "Claude Code", "hunk.rs", 34),
        ];
        assert_eq!(
            merge_duplicates(&assistant, &findings).unwrap(),
            vec![vec!["b".to_string(), "a".to_string()]]
        );
    }
}
