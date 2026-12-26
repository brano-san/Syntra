import argparse
import bisect
import json
import math
from pathlib import Path


def distribution(values):
    ordered = sorted(values)
    if not ordered:
        return None
    return {
        label: round(ordered[math.ceil(q * len(ordered)) - 1], 3)
        for label, q in (("p50", .50), ("p95", .95), ("p99", .99), ("max", 1.))
    }


def summarize(file, wheel):
    with file.open(encoding="utf-8") as source:
        header = json.loads(next(source))
        if header.get("kind") != "summary" or header.get("format") != 1:
            raise ValueError("Expected a Syntra trace export")
        events = [json.loads(line) for line in source]
    inputs = [e["us"] for e in events if e["kind"] == "input" and e["source"] in ("wheel", "precision")]
    if wheel:
        if len(inputs) < 2 or inputs[-1] - inputs[0] <= 300000:
            raise ValueError("Record a continuous wheel sweep longer than 300 ms")
        events = [e for e in events if inputs[0] + 150000 < e["us"] < inputs[-1] - 150000]
    rate = None
    previous = None
    intervals = []
    missed = 0
    submits = []
    preparation = []
    span = 0
    for event in events:
        kind = event["kind"]
        if kind == "frame" and rate != event["hz"]:
            rate = event["hz"]
            previous = None
        elif kind == "submit":
            submits.append(event["us"])
        elif kind == "span" and event["stage"] == "prepare":
            preparation.append(event["elapsed_us"] / 1000)
        elif kind == "display" and rate and rate > 0:
            current = event["refresh"]
            if previous is not None and current > previous:
                ticks = current - previous
                intervals.append(ticks * 1000 / rate)
                span += ticks
                missed += ticks - 1
            previous = current
    submits.sort()
    wheel_to_submit = []
    for event in events:
        if event["kind"] == "input" and event["source"] in ("wheel", "precision"):
            i = bisect.bisect_left(submits, event["us"])
            if i < len(submits):
                wheel_to_submit.append((submits[i] - event["us"]) / 1000)
    return {
        "dropped": header["dropped"],
        "evicted": header["evicted"],
        "wheel_samples": len(inputs),
        "prepare_ms": distribution(preparation),
        "wheel_to_next_submit_ms": distribution(wheel_to_submit),
        "submit_ms": distribution((b - a) / 1000 for a, b in zip(submits, submits[1:])),
        "dxgi_display_ms": distribution(intervals),
        "dxgi_refresh_periods": span or None,
        "dxgi_intervals": len(intervals),
        "dxgi_unused_refreshes": missed if intervals else None,
    }


def main():
    parser = argparse.ArgumentParser(description="Summarize Syntra traces. Idle time is included unless trimmed.")
    parser.add_argument("--wheel", action="store_true", help="Limit analysis to a wheel sweep, trimming 150 ms at each end.")
    parser.add_argument("trace", type=Path)
    args = parser.parse_args()
    print(json.dumps(summarize(args.trace, args.wheel), indent=2))


if __name__ == "__main__":
    main()
