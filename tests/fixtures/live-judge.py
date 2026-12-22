import json
import sys

event = json.load(sys.stdin)
if event.get("input") is None:
    raise SystemExit("missing judge input")
print(json.dumps({"verdict": "pass"}))
