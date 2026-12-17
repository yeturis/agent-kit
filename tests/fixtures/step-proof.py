import hashlib
import hmac
import json
import sys


def canonical(value):
    return json.dumps(value, sort_keys=True, separators=(",", ":")).encode()


def sign(value):
    return hmac.new(b"fixture-key", canonical(value), hashlib.sha256).hexdigest()


tamper = sys.argv[1] == "--tamper"
command = sys.argv[2] if tamper else sys.argv[1]
request = json.load(sys.stdin)
if command == "pre-tool":
    prediction = dict(request)
    prediction["prediction_id"] = hashlib.sha256(canonical(request)).hexdigest()
    prediction["proof"] = sign(prediction)
    print(json.dumps(prediction))
elif command == "post-tool":
    prediction = request["prediction"]
    proof = prediction.pop("proof")
    if not hmac.compare_digest(proof, sign(prediction)):
        raise ValueError("tampered prediction")
    if prediction["action_id"] != request["event"]["action_id"] or prediction["tool"] != request["event"]["tool"] or prediction["expected_input"] != request["event"]["input"]:
        raise ValueError("dispatch binding mismatch")
    observations = request["observations"]
    if not observations:
        status = "unknown"
    elif observations[0].get("error"):
        status = "unknown"
    elif observations[0] == request["event"]["input"]:
        status = "confirmed"
    else:
        status = "mismatch"
    report = {"status": status, "prediction_id": prediction["prediction_id"], "write_retried": False, "visible": True, "read_attempts": len(observations), "items": []}
    if status == "mismatch":
        report["items"] = [{"mismatched_fields": ["status"]}]
    if request.get("task_type") and request.get("confidence") is not None and status in ("confirmed", "mismatch"):
        report["escalation"] = {"task_type": request["task_type"], "confidence": request["confidence"], "correct": status == "confirmed"}
    report["proof"] = "tampered" if tamper else sign(report)
    print(json.dumps(report))
elif command == "final-hook":
    report = dict(request["reports"][0]["report"])
    proof = report.pop("proof")
    if not hmac.compare_digest(proof, sign(report)):
        raise ValueError("tampered report")
    print(json.dumps({"disposition": "done" if report["status"] == "confirmed" else "blocked"}))
elif command == "action":
    print(json.dumps({"outcome": "timeout" if request["tool"] == "timeout" else "success"}))
elif command == "sense":
    print(json.dumps({"target": {"id": "r1"}, "fields": {"status": "sent"}}))
elif command == "judge":
    print(json.dumps({"verdict": "pass"}))
elif command == "record":
    print(json.dumps({"recorded": True}))
else:
    raise ValueError(command)
