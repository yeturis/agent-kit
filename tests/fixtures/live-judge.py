import json
import sys
import time

if len(sys.argv) > 1 and sys.argv[1] == "sleep":
    time.sleep(5)
    raise SystemExit("sleeping judge")

event = json.load(sys.stdin)
if event.get("input") is None:
    raise SystemExit("missing judge input")
if len(sys.argv) > 1:
    with open(sys.argv[1], "a", encoding="utf-8") as marker:
        marker.write(event["event_id"] + "\n")
print(json.dumps({"verdict": "pass"}))
