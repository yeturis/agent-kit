use agent_kit::Catalog;

#[test]
fn bundled_catalog_is_valid_and_names_every_public_kit() {
    let catalog = Catalog::bundled();
    catalog.validate().unwrap();
    assert_eq!(catalog.plugins.len(), 10);
    assert_eq!(catalog.contracts.len(), 7);
    assert_eq!(catalog.roadmap.len(), 2);
}

#[test]
fn recommends_the_right_plugin_without_hardcoding_a_query() {
    let catalog = Catalog::bundled();
    assert_eq!(
        catalog.recommend("proof done verification")[0].id,
        "agent-proof-of-done"
    );
    assert_eq!(
        catalog.recommend("confidence escalation risk")[0].id,
        "agent-escalation-gate"
    );
}

#[test]
fn rejects_duplicate_ids_and_unknown_contracts() {
    let mut catalog = Catalog::bundled();
    catalog.plugins.push(catalog.plugins[0].clone());
    assert!(catalog.validate().is_err());
    let mut catalog = Catalog::bundled();
    catalog.plugins[0].contract = "unknown".into();
    assert!(catalog.validate().is_err());
}

#[test]
fn roadmap_can_recommend_a_registered_plugin() {
    let catalog = Catalog::bundled();
    let item = catalog.recommend_roadmap("golden eval")[0];
    assert_eq!(item.plugin, "agent-golden-eval");
    assert_eq!(item.status, "published");
}

#[test]
fn every_plugin_has_a_consumable_game_plan() {
    let catalog = Catalog::bundled();
    for plugin in &catalog.plugins {
        let guide = catalog.guide(&plugin.id).unwrap();
        assert!(!guide.objective.is_empty());
        assert!(!guide.commands.is_empty());
    }

    assert_eq!(
        catalog.plan("ship-safely").unwrap().steps[0].plugin,
        "agent-task-bound-writes"
    );
    assert_eq!(
        catalog.plan("improve-evals").unwrap().steps[0].plugin,
        "agent-golden-eval"
    );
    assert!(
        catalog
            .guide("agent-golden-eval")
            .unwrap()
            .commands
            .iter()
            .any(|command| command.contains("init"))
    );
    assert!(
        catalog
            .guide("agent-golden-eval")
            .unwrap()
            .commands
            .iter()
            .any(|command| command.contains("health"))
    );
}

#[test]
fn full_catalog_serializes_plugins_guides_and_plans_together() {
    let catalog = Catalog::bundled();
    let value = serde_json::to_value(catalog).unwrap();
    assert_eq!(value["plugins"].as_array().unwrap().len(), 10);
    assert_eq!(value["guides"].as_object().unwrap().len(), 10);
    assert!(!value["plans"].as_array().unwrap().is_empty());
}

#[test]
fn ambiguous_plan_queries_do_not_choose_silently() {
    let catalog = Catalog::bundled();
    assert!(catalog.plan("agent").is_none());
    assert!(catalog.plan("ship-safely").is_some());
}

#[test]
fn policy_guide_uses_the_agent_prefixed_binary() {
    let catalog = Catalog::bundled();
    assert!(
        catalog.guide("agent-policy-lookup").unwrap().commands[0]
            .starts_with("agent-policy-lookup")
    );
}
