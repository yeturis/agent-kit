use agent_affective_telemetry::{
    CAPTURE_SCHEMA, Capture, Config, EXAMPLE, SCHEMA, parse_replay, shadow,
};
use std::{
    env, fs,
    io::{self, Read},
    process::ExitCode,
};

fn read(path: &str) -> Result<String, String> {
    if path == "-" {
        let mut input = String::new();
        io::stdin()
            .read_to_string(&mut input)
            .map_err(|e| e.to_string())?;
        Ok(input)
    } else {
        fs::read_to_string(path).map_err(|e| e.to_string())
    }
}

fn print(value: &impl serde::Serialize) -> Result<(), String> {
    println!(
        "{}",
        serde_json::to_string_pretty(value).map_err(|e| e.to_string())?
    );
    Ok(())
}

fn run(args: &[String]) -> Result<(), String> {
    match args {
        [command] if command == "help" || command == "--help" => {
            println!(
                "agent-affective-telemetry schema | example | capture <path|-> | shadow <path|-> [--config <path>] | shadow --example [--config <path>]"
            );
            Ok(())
        }
        [command] if command == "schema" => {
            print(&serde_json::from_str::<serde_json::Value>(SCHEMA).map_err(|e| e.to_string())?)
        }
        [command] if command == "example" => {
            print(&serde_json::from_str::<serde_json::Value>(EXAMPLE).map_err(|e| e.to_string())?)
        }
        [command, path] if command == "capture" => {
            let capture: Capture = serde_json::from_str(&read(path)?).map_err(|e| e.to_string())?;
            capture.validate()?;
            if capture.schema != CAPTURE_SCHEMA {
                return Err("invalid capture schema".into());
            }
            print(&capture)
        }
        [command, path, rest @ ..] if command == "shadow" => {
            let config = match rest {
                [] => Config::default(),
                [flag, config] if flag == "--config" => {
                    serde_json::from_str(&read(config)?).map_err(|e| e.to_string())?
                }
                _ => return Err("usage: shadow <path|-> [--config <path>]".into()),
            };
            let text = if path == "--example" {
                EXAMPLE.to_string()
            } else {
                read(path)?
            };
            let replay = parse_replay(&text)?;
            print(&shadow(&replay, &config)?)
        }
        _ => Err("usage: agent-affective-telemetry --help".into()),
    }
}

fn main() -> ExitCode {
    let args: Vec<_> = env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}
