"""Prints which tool found which bug, and what else it reported.

A bug is found if there is a report of the right kind in the right function, and
its route goes through the code with the mistake. So a report about something else
in that function does not count. Read the reports before you trust the table.
"""

import collections
import json
import os
import pathlib
import re

HERE = pathlib.Path(__file__).parent
DIR = pathlib.Path(os.environ.get("BENCH_DIR", pathlib.Path.home() / ".cache/zeroday-bench"))
BUGS = json.loads((HERE / "bugs.json").read_text())

# Weaknesses that count for each kind of bug, by CWE number.
KINDS = {
    "sql-injection": {89, 943},
    "path-traversal": {22, 23, 36, 59, 73},
    "ssrf": {918},
    "command-injection": {77, 78, 88},
}
# zeroday has no CWE numbers.
OURS = {
    "sql-injection": {89},
    "path-traversal": {22},
    "archive-path": {22},
    "command-injection": {78},
    "request-forgery": {918},
}

# One report. `code` is every line of its route.
Hit = collections.namedtuple("Hit", "rule cwes path line code")


def cwes(text):
    return {int(n) for n in re.findall(r"cwe-0*(\d+)", json.dumps(text).lower())}


def zeroday(run):
    for file in run.glob("issues/*.json"):
        issue = json.loads(file.read_text())
        code = [stop["code"] for stop in issue.get("route", [])] + [issue["code"]]
        kinds = OURS.get(issue["rule"], set())
        yield Hit(issue["rule"], kinds, issue["path"], issue["line"], code)


def rules(run):
    """Our own rule for a project counts for its bug, whatever kind that is."""
    name = run.name.rsplit("-", 1)[0]
    every = set().union(*KINDS.values())
    for file in run.glob("issues/*.json"):
        issue = json.loads(file.read_text())
        if issue["rule"] == name:
            yield Hit(name, every, issue["path"], issue["line"], [])


def semgrep(run):
    # Its own folder is part of each path.
    source = f"{DIR}/src-{run.name}/"
    for hit in json.loads(run.with_name(run.name + ".json").read_text())["results"]:
        rule = hit["check_id"].split(".")[-1]
        path = hit["path"].removeprefix(source)
        kinds = cwes(hit["extra"]["metadata"].get("cwe", ""))
        yield Hit(rule, kinds, path, hit["start"]["line"], [hit["extra"].get("lines", "")])


def codeql(run):
    result = json.loads(run.with_name(run.name + ".sarif").read_text())["runs"][0]
    tool = result["tool"]
    rules = list(tool["driver"].get("rules", []))
    for extension in tool.get("extensions", []):
        rules += extension.get("rules", [])
    tags = {rule["id"]: cwes(rule["properties"].get("tags", [])) for rule in rules}
    source = DIR / f"src-{run.name}"

    def where(location):
        place = location["physicalLocation"]
        return place["artifactLocation"]["uri"], place["region"]["startLine"]

    def text(place):
        path, line = place
        file = source / path
        # A route can go through a library, which is somewhere else.
        return file.read_text().split("\n")[line - 1] if file.is_file() else ""

    for hit in result["results"]:
        flows = [thread for flow in hit.get("codeFlows", []) for thread in flow["threadFlows"]]
        stops = [where(stop["location"]) for flow in flows for stop in flow["locations"]]
        path, line = where(hit["locations"][0])
        code = [text(place) for place in [*stops, (path, line)]]
        yield Hit(hit["ruleId"], tags[hit["ruleId"]], path, line, code)


def lines_of(source, bug):
    """Each line of the functions with the bug, with its file. Every line, if it names no function."""
    found = set()
    for file, functions in bug["places"].items():
        # A fix can add a file.
        if not (source / file).is_file():
            continue
        text = (source / file).read_text().split("\n")
        if not functions:
            found.update((file, at) for at in range(1, len(text) + 1))
        for number, line in enumerate(text):
            name = re.match(r"(\s*).*\bfn (\w+)", line)
            if name and name[2] in functions:
                end = number
                # A function without a body ends at once.
                while not line.rstrip().endswith(";") and text[end] != name[1] + "}":
                    end += 1
                found.update((file, at) for at in range(number + 1, end + 2))
    return found


def main():
    for tool in (zeroday, semgrep, codeql, rules):
        for bug in BUGS:
            if tool is rules and not bug.get("rule"):
                continue
            row, there, others = [], {}, {}
            for version in ("before", "after"):
                name = f"{bug['name']}-{version}"
                run = DIR / "out" / tool.__name__ / name
                if not (run.exists() or list(run.parent.glob(name + ".*"))):
                    row.append(f"{version}: not run")
                    continue
                hits = list(tool(run))
                lines = lines_of(DIR / f"src-{name}", bug)
                kinds = set().union(*(KINDS[kind] for kind in bug["kinds"]))
                near = [hit for hit in hits if hit.cwes & kinds and (hit.path, hit.line) in lines]
                is_it = lambda hit: tool is rules or any(bug["through"] in code for code in hit.code)
                there[version] = sorted({(h.rule, h.path, h.line) for h in near if is_it(h)})
                others[version] = sorted({(h.rule, h.path, h.line) for h in near} - set(there[version]))
                count = collections.Counter(hit.rule for hit in hits)
                all_rules = ", ".join(f"{n} {rule}" for rule, n in count.most_common())
                row.append(f"{version}: {len(hits)} reports ({all_rules})")
            verdict = "not run"
            if "before" in there:
                verdict = "found" if there["before"] else "missed"
            if verdict == "found" and "after" not in there:
                verdict = "found, but nobody scanned the fix"
            elif verdict == "found" and there["after"]:
                verdict = "found, still there after the fix"
            print(f"{tool.__name__:8} {bug['set']:6} {bug['name']:10} {verdict}")
            for line in row:
                print(f"    {line}")
            for title, found in (("", there), (", but about something else", others)):
                for version, places in found.items():
                    for rule, path, line in places:
                        print(f"    {version}: {rule} at {path}:{line}{title}")


main()
