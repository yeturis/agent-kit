use std::{
    fs,
    io::Write,
    path::PathBuf,
    process::{Command, Stdio},
};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FlowConfig {
    pub proof_binary: PathBuf,
    pub report: PathBuf,
    pub escalation: Option<Escalation>,
    pub replay: Option<Replay>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Escalation {
    pub binary: PathBuf,
    pub state: PathBuf,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Replay {
    pub binary: PathBuf,
    pub suite: PathBuf,
}

#[derive(Debug, Serialize)]
pub struct FlowResult {
    pub proof_status: String,
    pub escalation_recorded: bool,
    pub replay_verified: bool,
    pub replay_skipped: bool,
}

pub fn run(config: &FlowConfig) -> Result<FlowResult, String> {
    let text = fs::read_to_string(&config.report).map_err(|error| error.to_string())?;
    let report: Value = serde_json::from_str(&text).map_err(|error| error.to_string())?;
    let status = report
        .get("status")
        .and_then(Value::as_str)
        .ok_or("proof report missing status")?
        .to_owned();
    let proof = json!({"reports":[{"name":"action","report":report}]});
    let proof_result = execute(&config.proof_binary, &["final-hook"], Some(&proof))?;
    validate_proof(&status, &proof_result)?;
    let mut result = FlowResult {
        proof_status: status.clone(),
        escalation_recorded: false,
        replay_verified: false,
        replay_skipped: false,
    };
    if let (Some(escalation), Some(label)) = (&config.escalation, report.get("escalation")) {
        if !label.is_null() {
            validate_label(&status, label)?;
            execute(
                &escalation.binary,
                &[
                    "record",
                    "--state",
                    escalation
                        .state
                        .to_str()
                        .ok_or("invalid escalation state path")?,
                ],
                Some(label),
            )?;
            result.escalation_recorded = true;
        }
    }
    if let Some(replay) = &config.replay {
        if status == "confirmed" {
            let admission = execute(
                &replay.binary,
                &[
                    "verify",
                    replay.suite.to_str().ok_or("invalid replay suite path")?,
                ],
                None,
            )?;
            if admission.get("verified") != Some(&Value::Bool(true)) {
                return Err("replay admission did not return verified=true".into());
            }
            result.replay_verified = true;
        } else {
            result.replay_skipped = true;
        }
    }
    Ok(result)
}

fn validate_proof(status: &str, proof: &Value) -> Result<(), String> {
    if !matches!(
        status,
        "confirmed" | "mismatch" | "absent" | "unconfirmed" | "unknown"
    ) {
        return Err(format!("unknown proof status: {status}"));
    }
    let disposition = proof
        .get("disposition")
        .and_then(Value::as_str)
        .ok_or("proof final-hook did not return a disposition")?;
    if status == "confirmed" && disposition != "done" {
        return Err("proof final-hook did not confirm completion".into());
    }
    if status != "confirmed" && disposition == "done" {
        return Err("proof final-hook contradicted the report status".into());
    }
    Ok(())
}

fn validate_label(status: &str, label: &Value) -> Result<(), String> {
    if !matches!(status, "confirmed" | "mismatch" | "absent") {
        return Err("only conclusive proof may emit an escalation label".into());
    }
    if label
        .get("task_type")
        .and_then(Value::as_str)
        .is_none_or(str::is_empty)
    {
        return Err("escalation label missing task_type".into());
    }
    if label
        .get("confidence")
        .and_then(Value::as_f64)
        .is_none_or(|confidence| !confidence.is_finite() || !(0.0..=1.0).contains(&confidence))
    {
        return Err("escalation label confidence is invalid".into());
    }
    let correct = label
        .get("correct")
        .and_then(Value::as_bool)
        .ok_or("escalation label missing correct")?;
    if correct != (status == "confirmed") {
        return Err("escalation label contradicts proof status".into());
    }
    Ok(())
}

fn execute(
    binary: &std::path::Path,
    args: &[&str],
    input: Option<&Value>,
) -> Result<Value, String> {
    let mut command = Command::new(binary);
    command
        .args(args)
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command
        .spawn()
        .map_err(|error| format!("cannot start {}: {error}", binary.display()))?;
    if let Some(input) = input {
        let mut stdin = child.stdin.take().ok_or("child stdin unavailable")?;
        serde_json::to_writer(&mut stdin, input).map_err(|error| error.to_string())?;
        stdin.flush().map_err(|error| error.to_string())?;
    }
    let output = child
        .wait_with_output()
        .map_err(|error| error.to_string())?;
    if !output.status.success() {
        return Err(format!(
            "{} failed: {}",
            binary.display(),
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    if output.stdout.iter().all(u8::is_ascii_whitespace) {
        return Ok(Value::Null);
    }
    serde_json::from_slice(&output.stdout)
        .map_err(|error| format!("{} returned invalid JSON: {error}", binary.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proof_disposition_must_agree_with_report_status() {
        assert!(validate_proof("confirmed", &json!({"disposition":"done"})).is_ok());
        assert!(validate_proof("confirmed", &json!({"disposition":"blocked"})).is_err());
        assert!(validate_proof("mismatch", &json!({"disposition":"done"})).is_err());
        assert!(validate_proof("mismatch", &json!({"disposition":"blocked"})).is_ok());
    }

    #[test]
    fn escalation_label_must_match_conclusive_proof() {
        let label = json!({"task_type":"record","confidence":0.8,"correct":true});
        assert!(validate_label("confirmed", &label).is_ok());
        assert!(validate_label("mismatch", &label).is_err());
        assert!(validate_label("unconfirmed", &label).is_err());
    }
}
