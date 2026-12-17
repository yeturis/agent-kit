use std::{
    env,
    path::PathBuf,
    process::{Command, ExitCode},
};

use agent_kit::Catalog;
use serde::Serialize;

fn print(value: &impl Serialize) -> Result<(), String> {
    println!(
        "{}",
        serde_json::to_string_pretty(value).map_err(|error| error.to_string())?
    );
    Ok(())
}

fn run() -> Result<(), String> {
    let args: Vec<_> = env::args().skip(1).collect();
    let catalog = Catalog::bundled();
    catalog.validate()?;
    match args.as_slice() {
        [command] if command == "--help" || command == "help" => {
            println!("agent-kit catalog | list | contracts | roadmap | guides | plans | validate | show <id> | guide <id> | plan <goal> | install <id> [--into <path>|--dry-run] | recommend <need> | flow <config.json> | loop <config.json> <steps.json> | loop --example | loop --golden <config.json> <steps.json>");
            Ok(())
        }
        [command] if command == "catalog" || command == "manifest" => print(&catalog),
        [command] if command == "list" => print(&catalog.plugins),
        [command] if command == "contracts" => print(&catalog.contracts),
        [command] if command == "roadmap" => print(&catalog.roadmap),
        [command] if command == "guides" => print(&catalog.guides),
        [command] if command == "plans" => print(&catalog.plans),
        [command, id] if command == "guide" => {
            let guide = catalog.guide(id).ok_or_else(|| format!("unknown plugin: {id}"))?;
            print(guide)
        }
        [command, goal] if command == "plan" => {
            let plan = catalog.plan(goal).ok_or_else(|| format!("unknown goal: {goal}"))?;
            print(plan)
        }
        [command, path] if command == "flow" => {
            let text = std::fs::read_to_string(path).map_err(|error| error.to_string())?;
            let config = serde_json::from_str(&text).map_err(|error| error.to_string())?;
            print(&agent_kit::flow::run(&config)?)
        }
        [command, flag] if command == "loop" && flag == "--example" => {
            print(&agent_kit::step::example()?)
        }
        [command, flag] if command == "loop" && flag == "--golden-example" => {
            print(&agent_kit::step::golden_runs(&agent_kit::step::example()?, None))
        }
        [command, flag, config, steps] if command == "loop" && flag == "--golden" => {
            let config = std::fs::read_to_string(config).map_err(|error| error.to_string())?;
            let steps = std::fs::read_to_string(steps).map_err(|error| error.to_string())?;
            let config: agent_kit::step::LoopConfig = serde_json::from_str(&config).map_err(|error| error.to_string())?;
            let steps: Vec<agent_kit::step::StepInput> = serde_json::from_str(&steps).map_err(|error| error.to_string())?;
            let result = agent_kit::step::run(&config, &steps)?;
            print(&agent_kit::step::golden_runs(&result, config.run_id.as_deref()))
        }
        [command, config, steps] if command == "loop" => {
            let config = std::fs::read_to_string(config).map_err(|error| error.to_string())?;
            let steps = std::fs::read_to_string(steps).map_err(|error| error.to_string())?;
            let config = serde_json::from_str(&config).map_err(|error| error.to_string())?;
            let steps: Vec<agent_kit::step::StepInput> =
                serde_json::from_str(&steps).map_err(|error| error.to_string())?;
            print(&agent_kit::step::run(&config, &steps)?)
        }
        [command] if command == "validate" => print(&serde_json::json!({"valid":true,"plugins":catalog.plugins.len(),"contracts":catalog.contracts.len()})),
        [command, id] if command == "show" => {
            if let Some(plugin) = catalog.find(id) { return print(plugin); }
            if let Some(item) = catalog.roadmap.iter().find(|item| item.plugin == *id || item.id == *id) { return print(item); }
            Err(format!("unknown plugin: {id}"))
        }
        [command, id] if command == "install" => {
            let plugin = catalog.find(id).ok_or_else(|| format!("unknown plugin: {id}"))?;
            install(plugin, &PathBuf::from("plugins").join(id), false)
        }
        [command, id, flag, path] if command == "install" && flag == "--into" => {
            let plugin = catalog.find(id).ok_or_else(|| format!("unknown plugin: {id}"))?;
            install(plugin, &PathBuf::from(path), false)
        }
        [command, id, flag] if command == "install" && flag == "--dry-run" => {
            let plugin = catalog.find(id).ok_or_else(|| format!("unknown plugin: {id}"))?;
            install(plugin, &PathBuf::from("plugins").join(id), true)
        }
        [command, terms @ ..] if command == "recommend" && !terms.is_empty() => {
            let query = terms.join(" ");
            let plugins = catalog.recommend(&query);
            if plugins.is_empty() { print(&catalog.recommend_roadmap(&query)) } else { print(&plugins) }
        }
        _ => Err("usage: agent-kit catalog | list | contracts | roadmap | guides | plans | validate | show <id> | guide <id> | plan <goal> | install <id> | recommend <need> | flow <config.json> | loop <config.json> <steps.json> | loop --example | loop --golden <config.json> <steps.json>".into()),
    }
}

fn install(
    plugin: &agent_kit::Plugin,
    path: &std::path::Path,
    dry_run: bool,
) -> Result<(), String> {
    if path.exists() {
        return Err(format!("destination already exists: {}", path.display()));
    }
    if dry_run {
        return print(
            &serde_json::json!({"plugin":plugin.id,"command":format!("git clone --depth 1 {} {}",plugin.repository,path.display())}),
        );
    }
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let status = Command::new("git")
        .args(["clone", "--depth", "1", &plugin.repository])
        .arg(path)
        .status()
        .map_err(|error| error.to_string())?;
    if !status.success() {
        return Err(format!("git clone failed: {status}"));
    }
    print(&serde_json::json!({"plugin":plugin.id,"path":path,"status":"installed"}))
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::from(1)
        }
    }
}
