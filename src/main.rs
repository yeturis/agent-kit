use std::{
    env,
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    process::{Command, ExitCode},
    time::{SystemTime, UNIX_EPOCH},
};

use agent_kit::Catalog;
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;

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
            println!(
                "agent-kit catalog | list | contracts | roadmap | guides | plans | validate | show <id> | guide <id> | plan <goal> | install <id> [--into <path>|--dry-run] | recommend <need> | flow <config.json> | loop <config.json> <steps.json> | loop --example | loop --golden <config.json> <steps.json>\nagent-kit env init <id> --owner <owner> [--output <path>] | env validate <path> | env snapshot <path> | env import <path> --candidate <id> --golden <run-id>=<path> [--output <path>]\nagent-kit change propose <proposal.json> --ledger <path> | change evaluate <id> --env <path> --ledger <path> --baseline <path> --candidate <path> | change promote <id> --ledger <path> [--env <path>] | change rollback <id> --ledger <path> --reason <text> | change status --ledger <path>\nagent-kit classify <trace.json> | report --env <path> [--ledger <path>] [--results <path> ...]\nChange commands accept --at <unix-seconds> for reproducible records."
            );
            Ok(())
        }
        [command, rest @ ..] if command == "env" => environment(rest),
        [command, rest @ ..] if command == "change" => change(rest),
        [command, path] if command == "classify" => {
            print(&agent_kit::learn::classify_value(read(path)?)?)
        }
        [command, rest @ ..] if command == "report" => report(rest),
        [command] if command == "catalog" || command == "manifest" => print(&catalog),
        [command] if command == "list" => print(&catalog.plugins),
        [command] if command == "contracts" => print(&catalog.contracts),
        [command] if command == "roadmap" => print(&catalog.roadmap),
        [command] if command == "guides" => print(&catalog.guides),
        [command] if command == "plans" => print(&catalog.plans),
        [command, id] if command == "guide" => {
            let guide = catalog
                .guide(id)
                .ok_or_else(|| format!("unknown plugin: {id}"))?;
            print(guide)
        }
        [command, goal] if command == "plan" => {
            let plan = catalog
                .plan(goal)
                .ok_or_else(|| format!("unknown goal: {goal}"))?;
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
        [command, flag] if command == "loop" && flag == "--golden-example" => print(
            &agent_kit::step::golden_runs(&agent_kit::step::example()?, None),
        ),
        [command, flag, config, steps] if command == "loop" && flag == "--golden" => {
            let config = std::fs::read_to_string(config).map_err(|error| error.to_string())?;
            let steps = std::fs::read_to_string(steps).map_err(|error| error.to_string())?;
            let config: agent_kit::step::LoopConfig =
                serde_json::from_str(&config).map_err(|error| error.to_string())?;
            let steps: Vec<agent_kit::step::StepInput> =
                serde_json::from_str(&steps).map_err(|error| error.to_string())?;
            let result = agent_kit::step::run(&config, &steps)?;
            print(&agent_kit::step::golden_runs(
                &result,
                config.run_id.as_deref(),
            ))
        }
        [command, config, steps] if command == "loop" => {
            let config = std::fs::read_to_string(config).map_err(|error| error.to_string())?;
            let steps = std::fs::read_to_string(steps).map_err(|error| error.to_string())?;
            let config = serde_json::from_str(&config).map_err(|error| error.to_string())?;
            let steps: Vec<agent_kit::step::StepInput> =
                serde_json::from_str(&steps).map_err(|error| error.to_string())?;
            print(&agent_kit::step::run(&config, &steps)?)
        }
        [command] if command == "validate" => print(
            &serde_json::json!({"valid":true,"plugins":catalog.plugins.len(),"contracts":catalog.contracts.len()}),
        ),
        [command, id] if command == "show" => {
            if let Some(plugin) = catalog.find(id) {
                return print(plugin);
            }
            if let Some(item) = catalog
                .roadmap
                .iter()
                .find(|item| item.plugin == *id || item.id == *id)
            {
                return print(item);
            }
            Err(format!("unknown plugin: {id}"))
        }
        [command, id] if command == "install" => {
            let plugin = catalog
                .find(id)
                .ok_or_else(|| format!("unknown plugin: {id}"))?;
            install(plugin, &PathBuf::from("plugins").join(id), false)
        }
        [command, id, flag, path] if command == "install" && flag == "--into" => {
            let plugin = catalog
                .find(id)
                .ok_or_else(|| format!("unknown plugin: {id}"))?;
            install(plugin, &PathBuf::from(path), false)
        }
        [command, id, flag] if command == "install" && flag == "--dry-run" => {
            let plugin = catalog
                .find(id)
                .ok_or_else(|| format!("unknown plugin: {id}"))?;
            install(plugin, &PathBuf::from("plugins").join(id), true)
        }
        [command, terms @ ..] if command == "recommend" && !terms.is_empty() => {
            let query = terms.join(" ");
            let plugins = catalog.recommend(&query);
            if plugins.is_empty() {
                print(&catalog.recommend_roadmap(&query))
            } else {
                print(&plugins)
            }
        }
        _ => Err("usage: agent-kit --help".into()),
    }
}

fn flags(
    args: &[String],
    repeat: &[&str],
) -> Result<std::collections::BTreeMap<String, Vec<String>>, String> {
    let mut values = std::collections::BTreeMap::<String, Vec<String>>::new();
    let mut iter = args.iter();
    while let Some(flag) = iter.next() {
        if !flag.starts_with("--") {
            return Err(format!("expected a --flag, got: {flag}"));
        }
        if values.contains_key(flag) && !repeat.contains(&flag.as_str()) {
            return Err(format!("duplicate flag: {flag}"));
        }
        let value = iter
            .next()
            .ok_or_else(|| format!("missing value for {flag}"))?;
        if value.starts_with("--") {
            return Err(format!("missing value for {flag}"));
        }
        values.entry(flag.clone()).or_default().push(value.clone());
    }
    Ok(values)
}

type Flags = std::collections::BTreeMap<String, Vec<String>>;

fn flag<'a>(flags: &'a Flags, key: &str) -> Option<&'a str> {
    flags
        .get(key)
        .and_then(|values| values.first())
        .map(String::as_str)
}

fn required<'a>(flags: &'a Flags, key: &str) -> Result<&'a str, String> {
    flag(flags, key).ok_or_else(|| format!("missing {key}"))
}

fn allowed(flags: &Flags, names: &[&str]) -> Result<(), String> {
    if let Some(key) = flags.keys().find(|key| !names.contains(&key.as_str())) {
        return Err(format!("unknown flag: {key}"));
    }
    Ok(())
}

fn read<T: DeserializeOwned>(path: impl AsRef<Path>) -> Result<T, String> {
    let path = path.as_ref();
    let text = fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))?;
    serde_json::from_str(&text).map_err(|error| format!("{}: {error}", path.display()))
}

fn write(path: impl AsRef<Path>, value: &impl Serialize, create: bool) -> Result<(), String> {
    let path = path.as_ref();
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let mut text = serde_json::to_string_pretty(value).map_err(|error| error.to_string())?;
    text.push('\n');
    if create {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .map_err(|error| format!("{}: {error}", path.display()))?;
        file.write_all(text.as_bytes())
            .map_err(|error| error.to_string())?;
    } else {
        let name = path.file_name().ok_or("ledger path must name a file")?;
        let mut temp = std::ffi::OsString::from(name);
        temp.push(format!(".{}.tmp", std::process::id()));
        let temp = path.with_file_name(temp);
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)
            .map_err(|error| format!("{}: {error}", temp.display()))?;
        if let Err(error) = file
            .write_all(text.as_bytes())
            .and_then(|_| file.sync_all())
        {
            drop(file);
            let _ = fs::remove_file(&temp);
            return Err(error.to_string());
        }
        drop(file);
        if let Err(error) = fs::rename(&temp, path) {
            let _ = fs::remove_file(&temp);
            return Err(format!("{}: {error}", path.display()));
        }
    }
    Ok(())
}

fn timestamp(flags: &Flags) -> Result<u64, String> {
    if let Some(at) = flag(flags, "--at") {
        return at
            .parse()
            .map_err(|_| "--at must be Unix seconds".to_string());
    }
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .map_err(|error| error.to_string())
}

fn environment(args: &[String]) -> Result<(), String> {
    use agent_kit::learn::{Environment, snapshot, template, validate_environment};
    let [command, rest @ ..] = args else {
        return Err("usage: agent-kit env init <id> --owner <owner> | env validate <path> | env snapshot <path>".into());
    };
    match (command.as_str(), rest) {
        ("init", [id, rest @ ..]) => {
            let flags = flags(rest, &[])?;
            allowed(&flags, &["--owner", "--output"])?;
            let owner = required(&flags, "--owner")?;
            let value = template(id, owner)?;
            let default = PathBuf::from("environments").join(format!("{id}.json"));
            let path = flag(&flags, "--output").map_or(default.as_path(), Path::new);
            write(path, &value, true)?;
            print(&serde_json::json!({"path":path,"id":id,"status":"created","warning":"replace template text with real work before promotion"}))
        }
        ("validate", [path]) | ("snapshot", [path]) => {
            let environment: Environment = read(path)?;
            let check = validate_environment(&environment);
            if command == "snapshot" {
                if !check.valid { return Err(check.errors.join("; ")); }
                return print(&snapshot(&environment));
            }
            if !check.valid {
                return Err(format!("{}: {}", path, check.errors.join("; ")));
            }
            print(&check)
        }
        ("import", [path, rest @ ..]) => {
            let flags = flags(rest, &["--golden"])?;
            allowed(&flags, &["--candidate", "--golden", "--output"])?;
            let environment = read(path)?;
            let candidate = required(&flags, "--candidate")?;
            let batches = flags.get("--golden").ok_or("missing --golden <run-id>=<path>")?
                .iter().map(|spec| {
                    let (id, path) = spec.split_once('=').ok_or("--golden must be <run-id>=<path>")?;
                    Ok((id.to_owned(), read(path)?))
                }).collect::<Result<Vec<_>, String>>()?;
            let result = agent_kit::learn::import_golden(&environment, candidate, &batches)?;
            if let Some(path) = flag(&flags, "--output") {
                write(path, &result, true)?;
                print(&serde_json::json!({"path":path,"status":"imported","candidate":candidate}))
            } else {
                print(&result)
            }
        }
        _ => Err("usage: agent-kit env init <id> --owner <owner> | env validate <path> | env snapshot <path> | env import <path> --candidate <id> --golden <run-id>=<path>".into()),
    }
}

fn change(args: &[String]) -> Result<(), String> {
    use agent_kit::learn::{Environment, Ledger, Proposal};
    let [command, rest @ ..] = args else {
        return Err("usage: agent-kit change propose|evaluate|promote|rollback|status".into());
    };
    let (id, flags) = match (command.as_str(), rest) {
        ("propose", [path, rest @ ..]) | ("evaluate", [path, rest @ ..]) | ("promote", [path, rest @ ..]) | ("rollback", [path, rest @ ..]) => (Some(path.as_str()), flags(rest, &[])?),
        ("status", rest) => (None, flags(rest, &[])?),
        _ => return Err("usage: agent-kit change propose <proposal.json> | evaluate <id> | promote <id> | rollback <id> | status".into()),
    };
    let permitted: &[&str] = match command.as_str() {
        "propose" => &["--ledger", "--at"],
        "evaluate" => &["--ledger", "--env", "--baseline", "--candidate", "--at"],
        "promote" => &["--ledger", "--env", "--at"],
        "rollback" => &["--ledger", "--reason", "--at"],
        "status" => &["--ledger"],
        _ => unreachable!(),
    };
    allowed(&flags, permitted)?;
    let ledger_path = required(&flags, "--ledger")?;
    let now = timestamp(&flags)?;
    let mut ledger = if Path::new(ledger_path).exists() {
        let value: Ledger = read(ledger_path)?;
        value.verify()?;
        value
    } else if command == "propose" {
        let proposal: Proposal = read(id.ok_or("missing proposal path")?)?;
        Ledger::new(&proposal.environment)
    } else {
        return Err(format!("ledger does not exist: {ledger_path}"));
    };
    match command.as_str() {
        "propose" => {
            let proposal = read(id.ok_or("missing proposal path")?)?;
            let event = ledger.propose(&proposal, now)?;
            let output = serde_json::to_value(event).map_err(|error| error.to_string())?;
            write(ledger_path, &ledger, false)?;
            print(&output)
        }
        "evaluate" => {
            let id = id.ok_or("missing change id")?;
            let environment: Environment = read(required(&flags, "--env")?)?;
            let baseline = read(required(&flags, "--baseline")?)?;
            let candidate = read(required(&flags, "--candidate")?)?;
            let result = ledger.evaluate(id, &environment, &baseline, &candidate, now)?;
            write(ledger_path, &ledger, false)?;
            print(&result)
        }
        "promote" => {
            let id = id.ok_or("missing change id")?;
            if let Some(path) = flag(&flags, "--env") {
                let environment: Environment = read(path)?;
                let check = agent_kit::learn::validate_environment(&environment);
                if !check.valid {
                    return Err(check.errors.join("; "));
                }
                if environment.id != ledger.environment
                    || ledger.events.last().is_none_or(|event| {
                        event.change != id
                            || event.data.get("environment_digest").and_then(Value::as_str)
                                != Some(check.digest.as_str())
                    })
                {
                    return Err("the environment differs from the evaluated snapshot".into());
                }
            }
            let event = ledger.promote(id, now)?;
            let output = serde_json::to_value(event).map_err(|error| error.to_string())?;
            write(ledger_path, &ledger, false)?;
            print(&output)
        }
        "rollback" => {
            let id = id.ok_or("missing change id")?;
            let event = ledger.rollback(id, required(&flags, "--reason")?, now)?;
            let output = serde_json::to_value(event).map_err(|error| error.to_string())?;
            write(ledger_path, &ledger, false)?;
            print(&output)
        }
        "status" => print(&ledger.status()?),
        _ => unreachable!(),
    }
}

fn report(args: &[String]) -> Result<(), String> {
    use agent_kit::learn::{Environment, Ledger, Results};
    let flags = flags(args, &["--results"])?;
    allowed(&flags, &["--env", "--ledger", "--results"])?;
    let environment: Environment = read(required(&flags, "--env")?)?;
    let ledger = flag(&flags, "--ledger").map(read::<Ledger>).transpose()?;
    let results = flags
        .get("--results")
        .into_iter()
        .flatten()
        .map(read::<Results>)
        .collect::<Result<Vec<_>, _>>()?;
    print(&agent_kit::learn::report(
        &environment,
        ledger.as_ref(),
        &results,
    )?)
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
