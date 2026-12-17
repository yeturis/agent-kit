use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
pub mod flow;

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
pub struct Catalog {
    pub plugins: Vec<Plugin>,
    pub contracts: Vec<Contract>,
    #[serde(default)]
    pub roadmap: Vec<RoadmapItem>,
}

impl Catalog {
    pub fn bundled() -> Self {
        serde_json::from_str(include_str!("../catalog.json"))
            .expect("bundled agent catalog is valid")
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
        }
        Ok(())
    }

    pub fn find(&self, id: &str) -> Option<&Plugin> {
        self.plugins.iter().find(|plugin| plugin.id == id)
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
