use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
pub mod flow;
pub mod learn;
pub mod live;
pub mod step;

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Plugin {
    pub id: String,
    pub name: String,
    pub repository: String,
    pub summary: String,
    pub tags: Vec<String>,
    pub contract: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Contract {
    pub id: String,
    pub description: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct RoadmapItem {
    pub id: String,
    pub name: String,
    pub status: String,
    pub plugin: String,
    pub summary: String,
    #[serde(default)]
    pub repository: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct GamePlan {
    pub objective: String,
    pub when_to_use: String,
    pub inputs: Vec<String>,
    pub outputs: Vec<String>,
    pub failure_behavior: String,
    pub prerequisites: Vec<String>,
    pub next: Vec<String>,
    pub commands: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct PlanStep {
    pub plugin: String,
    pub action: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Plan {
    pub id: String,
    pub goal: String,
    pub steps: Vec<PlanStep>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Catalog {
    pub plugins: Vec<Plugin>,
    pub contracts: Vec<Contract>,
    #[serde(default)]
    pub roadmap: Vec<RoadmapItem>,
    #[serde(default)]
    pub guides: BTreeMap<String, GamePlan>,
    #[serde(default)]
    pub plans: Vec<Plan>,
}

impl Catalog {
    pub fn bundled() -> Self {
        let mut catalog: Self = serde_json::from_str(include_str!("../catalog.json"))
            .expect("bundled agent catalog is valid");
        let guides: serde_json::Value = serde_json::from_str(include_str!("../gameplans.json"))
            .expect("bundled agent game plans are valid");
        catalog.guides = serde_json::from_value(guides["guides"].clone()).expect("valid guides");
        catalog.plans = serde_json::from_value(guides["plans"].clone()).expect("valid plans");
        catalog
    }

    pub fn validate(&self) -> Result<(), String> {
        let mut ids = BTreeSet::new();
        let mut urls = BTreeSet::new();
        let contracts: BTreeSet<_> = self
            .contracts
            .iter()
            .map(|contract| contract.id.as_str())
            .collect();
        if contracts.len() != self.contracts.len() {
            return Err("duplicate contract ID".into());
        }
        let roadmap_ids: BTreeSet<_> = self.roadmap.iter().map(|item| item.id.as_str()).collect();
        if roadmap_ids.len() != self.roadmap.len() {
            return Err("duplicate roadmap ID".into());
        }
        for item in &self.roadmap {
            if !matches!(
                item.status.as_str(),
                "planned" | "in_progress" | "published"
            ) {
                return Err(format!("invalid roadmap status for {}", item.id));
            }
            if item.status == "published"
                && !self.plugins.iter().any(|plugin| plugin.id == item.plugin)
            {
                return Err(format!(
                    "roadmap {} refers to unknown plugin {}",
                    item.id, item.plugin
                ));
            }
            if item.status != "published" && !item.plugin.starts_with("agent-") {
                return Err(format!(
                    "planned roadmap item {} must name an agent plugin",
                    item.id
                ));
            }
            if item
                .repository
                .as_ref()
                .is_some_and(|url| !url.starts_with("https://github.com/yeturis/"))
            {
                return Err(format!("invalid roadmap repository for {}", item.id));
            }
        }
        for plugin in &self.plugins {
            if !plugin.id.starts_with("agent-")
                || plugin.id.trim() != plugin.id
                || !ids.insert(&plugin.id)
            {
                return Err(format!("invalid or duplicate plugin ID: {}", plugin.id));
            }
            if !plugin.repository.starts_with("https://github.com/yeturis/")
                || !urls.insert(&plugin.repository)
            {
                return Err(format!(
                    "invalid or duplicate repository: {}",
                    plugin.repository
                ));
            }
            if plugin.tags.is_empty() || !contracts.contains(plugin.contract.as_str()) {
                return Err(format!(
                    "plugin {} has no tags or unknown contract",
                    plugin.id
                ));
            }
            let guide = self
                .guides
                .get(&plugin.id)
                .ok_or_else(|| format!("missing game plan for {}", plugin.id))?;
            if guide.objective.is_empty()
                || guide.when_to_use.is_empty()
                || guide.inputs.is_empty()
                || guide.outputs.is_empty()
                || guide.failure_behavior.is_empty()
                || guide.commands.is_empty()
            {
                return Err(format!("incomplete game plan for {}", plugin.id));
            }
        }
        let mut plan_ids = BTreeSet::new();
        for plan in &self.plans {
            if !plan_ids.insert(&plan.id)
                || plan.steps.is_empty()
                || plan.steps.iter().any(|step| !ids.contains(&step.plugin))
            {
                return Err(format!("invalid plan {}", plan.id));
            }
        }
        for (plugin, guide) in &self.guides {
            if guide.next.iter().any(|next| !ids.contains(next)) {
                return Err(format!("invalid next plugin for {plugin}"));
            }
        }
        Ok(())
    }

    pub fn find(&self, id: &str) -> Option<&Plugin> {
        self.plugins.iter().find(|plugin| plugin.id == id)
    }

    pub fn guide(&self, id: &str) -> Option<&GamePlan> {
        self.guides.get(id)
    }

    pub fn plan(&self, goal: &str) -> Option<&Plan> {
        if let Some(plan) = self.plans.iter().find(|plan| plan.id == goal) {
            return Some(plan);
        }
        let matches: Vec<_> = self
            .plans
            .iter()
            .filter(|plan| {
                plan.goal
                    .to_ascii_lowercase()
                    .contains(&goal.to_ascii_lowercase())
            })
            .collect();
        if matches.len() == 1 {
            matches.first().copied()
        } else {
            None
        }
    }

    pub fn recommend(&self, query: &str) -> Vec<&Plugin> {
        let query = query.to_ascii_lowercase();
        let terms: Vec<_> = query
            .split(|ch: char| !ch.is_ascii_alphanumeric())
            .filter(|term| !term.is_empty())
            .collect();
        let mut scored: Vec<_> = self
            .plugins
            .iter()
            .filter_map(|plugin| {
                let text = format!("{} {} {}", plugin.id, plugin.summary, plugin.tags.join(" "))
                    .to_ascii_lowercase();
                let score = terms.iter().filter(|term| text.contains(**term)).count();
                (score > 0).then_some((score, plugin))
            })
            .collect();
        scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.id.cmp(&b.1.id)));
        scored.into_iter().map(|(_, plugin)| plugin).collect()
    }

    pub fn recommend_roadmap(&self, query: &str) -> Vec<&RoadmapItem> {
        let query = query.to_ascii_lowercase();
        let terms: Vec<_> = query
            .split(|ch: char| !ch.is_ascii_alphanumeric())
            .filter(|term| !term.is_empty())
            .collect();
        self.roadmap
            .iter()
            .filter(|item| {
                let text =
                    format!("{} {} {}", item.id, item.name, item.summary).to_ascii_lowercase();
                terms.iter().any(|term| text.contains(*term))
            })
            .collect()
    }
}
