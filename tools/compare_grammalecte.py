"""Compare Gramfr's default and optional grammar profiles to the pinned Python engine."""

import argparse
from bisect import bisect_right
from collections import Counter, defaultdict
import json
from pathlib import Path
import re
import subprocess
import sys


def fixtures(rules):
    profiles = defaultdict(list)
    for line in rules.read_text(encoding="utf-8").split("\n"):
        if not line.startswith("TEST:"):
            continue
        text = line.removeprefix("TEST:").strip()
        option = ""
        tag = re.match(r"__([a-zA-Z0-9]+)__\s+", text)
        if tag:
            option = tag[1]
            text = text[tag.end():]
        text = re.sub(r"{{(.*?)}}", r"\1", text.split("->>", 1)[0].strip())
        profiles[option].append(text)
    return profiles


def compare(engine, executable, option, sentences):
    engine.resetOptions()
    if option:
        engine.setOption(option, True)
    reference = set()
    starts = [0]
    for row, text in enumerate(sentences):
        for error in engine.parse(text):
            start, end = (len(text[:error[key]].encode()) for key in ("nStart", "nEnd"))
            reference.add((
                row, error["sRuleId"], start, end, error["sMessage"],
                tuple(sorted(error["aSuggestions"])),
            ))
        starts.append(starts[-1] + len(text.encode()) + 1)

    command = [str(executable), "check", "--upstream", "--no-spelling", "--json"]
    if option:
        command += ["--enable-option", option]
    result = subprocess.run(command, input="\n".join(sentences) + "\n", text=True, capture_output=True)
    if result.returncode not in (0, 1):
        raise RuntimeError(result.stderr)
    found = set()
    for error in json.loads(result.stdout):
        start = error["span"]["start"]
        end = error["span"]["end"]
        row = bisect_right(starts, start) - 1
        found.add((
            row, error["rule_id"], start - starts[row], end - starts[row], error["message"],
            tuple(sorted(error["suggestions"])),
        ))
    missing, extra = reference - found, found - reference
    print(f"{option or 'default'} {len(reference & found)}/{len(reference)} exact, "
          f"{len(missing)} missing, {len(extra)} extra across {len(sentences)} fixtures", flush=True)
    return missing, extra


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("build_directory", type=Path)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--rules", type=Path, default=Path("upstream/grammalecte/gc_lang/fr/rules.grx"))
    parser.add_argument("--profile", action="append", help="Profile names, or 'default'; otherwise compare all")
    parser.add_argument("--strict", action="store_true", help="Fail if a diagnostic differs")
    args = parser.parse_args()
    sys.path.insert(0, str(args.build_directory.resolve()))
    from grammalecte.fr import gc_engine

    gc_engine.load("Python")
    missing, extra = Counter(), Counter()
    groups = fixtures(args.rules)
    if args.profile:
        groups = {name: groups[name] for profile in args.profile for name in ("" if profile == "default" else profile,)}
    for option, sentences in sorted(groups.items()):
        absent, added = compare(gc_engine, args.binary.resolve(), option, sentences)
        missing.update(item[1] for item in absent)
        extra.update(item[1] for item in added)
    print("Most frequent missing rule IDs", missing.most_common(12))
    print("Most frequent extra rule IDs", extra.most_common(12))
    return int(args.strict and bool(missing or extra))


if __name__ == "__main__":
    sys.exit(main())
