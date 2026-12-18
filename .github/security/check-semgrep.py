"""Keep all observations in evidence; block warnings, errors and scan failures."""
import json
import sys
from pathlib import Path

report = json.loads(Path(sys.argv[1]).read_text(encoding="utf-8-sig"))
results = report["results"]
errors = report["errors"]
blocking = [item for item in results if item["extra"]["severity"] in ("WARNING", "ERROR")]
print(f"Semgrep: {len(blocking)} blocking findings; {len(results)} total observations; {len(errors)} scan errors")
sys.exit(1 if blocking or errors else 0)
