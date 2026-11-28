"""Export native-compatible token rules from a built Grammalecte checkout."""
import argparse
import ast
import importlib
import json
import sys
from collections import Counter
from functools import lru_cache
from pathlib import Path

from rule_conditions import Unsupported, callback, condition, disambiguation, expression, regex, text

CATEGORIES = {
    "conf": "grammar", "loc": "grammar", "gn": "grammar", "infi": "grammar",
    "conj": "grammar", "ppas": "grammar", "imp": "grammar", "inte": "grammar",
    "vmode": "grammar", "bs": "style", "pleo": "style", "eleu": "style",
    "date": "grammar", "tu": "typography", "maj": "typography", "minis": "typography",
    "typo": "typography", "virg": "typography", "chim": "typography",
    "ocr": "grammar", "neg": "grammar", "mapos": "typography",
}


def uses_memo(value):
    if isinstance(value, dict):
        return value.get("kind") == "memo" or any(uses_memo(item) for item in value.values())
    return isinstance(value, list) and any(uses_memo(item) for item in value)


def action_group(keys, actions, functions):
    group = []
    for key in keys:
        _, option, test, kind, replacement, *args = actions[key]
        settings = {"option": option} if option else {}
        predicate = callback(functions, test, condition) if test else None
        if test and predicate is None:
            group.append({"action": expression("unknown_gate" if kind == ">" else "unknown_memo"), **settings})
            if kind == ">" and not option:
                break
            continue
        if uses_memo(predicate):
            settings["requires_memo"] = True
        effect = None
        if kind == ">":
            effect = expression("gate")
        elif kind == "-":
            start, end, start_limit, end_limit, match_case, priority, message, _ = args
            suggestion = callback(functions, replacement[1:], text) if replacement.startswith("=") else None
            if not message.startswith("=") and (not replacement.startswith("=") or suggestion):
                category = CATEGORIES.get(option or key.split("__")[1].split("_")[0], "grammar")
                effect = expression(
                    "report", id=key, option=option or "", category=category, description=message,
                    replacement=replacement, suggestion=suggestion, start=start, end=end,
                    after_start=start_limit != "<", before_end=end_limit != ">",
                    match_case=match_case, priority=priority,
                )
        elif kind == "~":
            start, end, match_case = args
            computed = callback(functions, replacement[1:], text) if replacement.startswith("=") else None
            if computed or not replacement.startswith("="):
                effect = expression("rewrite", start=start, end=end, replacement=replacement,
                                    computed=computed, match_case=match_case)
        elif kind in {"/", "!"}:
            start, end = args
            effect = expression("tag" if kind == "/" else "immune", start=start, end=end, value=replacement)
        elif kind == "&":
            start, end = args
            effect = expression("multi", start=start, end=end, readings=(replacement or ":HM").split("|"))
        elif kind == "=":
            effects = callback(functions, replacement, disambiguation)
            if effects:
                group.append({"condition": predicate, "action": effects[0], **settings})
                group.extend(
                    {"condition": expression("memo"), "action": followup, "requires_memo": True, **settings}
                    for followup in effects[1:]
                )
                continue
        group.append({"condition": predicate, "action": effect or expression("memo"), **settings})

    while group and group[-1]["action"]["kind"] in {"gate", "memo", "unknown_memo", "unknown_gate"}:
        group.pop()
    return group


def export_graph(nodes, actions, functions):
    def literal_arcs(node):
        for label, target in node.items():
            if isinstance(target, int) and (
                not label.startswith("<") or label in {"<", "<start>", "<end>"}
            ):
                yield label, target

    def supported(pattern):
        try:
            for part in pattern.split("¬", 1):
                regex(ast.Constant(part))
            return True
        except Unsupported:
            return False

    @lru_cache(maxsize=None)
    def prune(index):
        node = nodes[index]
        outgoing = {label: target for label, target in literal_arcs(node) if prune(target)}
        special = {
            kind: {label: target for label, target in node.get(key, {}).items() if prune(target)}
            for kind, key in (("lemmas", "<lemmas>"), ("meta", "<meta>"), ("tags", "<tags>"), ("phonetic", "<phonet>"))
        }
        patterns = {
            kind: [
                (pattern, uses_regex, target)
                for key, uses_regex in keys
                for pattern, target in node.get(key, {}).items()
                if (not uses_regex or supported(pattern)) and prune(target)
            ]
            for kind, keys in (
                ("morph", [("<morph>", False), ("<re_morph>", True)]),
                ("multi", [("<re_mmorph>", True)]),
                ("values", [("<re_value>", True)]),
            )
        }
        jump = node.get("<>")
        if jump is not None and not prune(jump):
            jump = None
        groups = [
            group
            for action_index in node.get("<rules>", {}).values()
            if (group := action_group(nodes[action_index], actions, functions))
        ]
        if outgoing or any(special.values()) or any(patterns.values()) or jump is not None or groups:
            return outgoing, special, patterns, jump, groups
        return None

    if not prune(0):
        return []
    indices = {0: 0}
    pending = [0]
    output = []
    for index in pending:
        outgoing, special, patterns, jump, groups = prune(index)
        targets = (
            *outgoing.values(),
            *(target for arcs in special.values() for target in arcs.values()),
            *(target for arcs in patterns.values() for _, _, target in arcs),
            *((jump,) if jump is not None else ()),
        )
        for target in targets:
            if target not in indices:
                indices[target] = len(pending)
                pending.append(target)
        output.append({
            "next": {label: indices[target] for label, target in outgoing.items()},
            **{kind: {label: indices[target] for label, target in arcs.items()} for kind, arcs in special.items()},
            **{
                kind: [
                    {"pattern": pattern, "regex": uses_regex, "target": indices[target]}
                    for pattern, uses_regex, target in arcs
                ]
                for kind, arcs in patterns.items()
            },
            "jump": indices[jump] if jump is not None else None,
            "groups": groups,
        })
    return output


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("build_directory", type=Path)
    parser.add_argument("destination", type=Path)
    parser.add_argument("--inflections", type=Path)
    parser.add_argument("--legacy", type=Path)
    args = parser.parse_args()
    sys.path.insert(0, str(args.build_directory.resolve()))
    graph = importlib.import_module("grammalecte.fr.gc_rules_graph")
    rules = importlib.import_module("grammalecte.fr.gc_rules")
    functions = importlib.import_module("grammalecte.fr.gc_functions")
    options = importlib.import_module("grammalecte.fr.gc_options").getDefaultOptions("Python")
    output = []
    late = False
    for option, group in rules.lSentenceRules:
        if option == "@@@@":
            for name, _ in group:
                nodes = export_graph(graph.dAllGraph[name], graph.dRule, functions)
                if nodes:
                    output.append({"option": name if name in options else "", "late": late, "nodes": nodes})
            late = True
    args.destination.write_text(
        json.dumps(output, ensure_ascii=False, separators=(",", ":")) + "\n",
        encoding="utf-8",
    )
    if args.legacy:
        engine = importlib.import_module("grammalecte.fr.gc_engine")
        option_module = importlib.import_module("grammalecte.fr.gc_options")
        identifiers = {}
        for groups in [rules.lParagraphRules, rules.lSentenceRules]:
            for option, rows in groups:
                if option == "@@@@":
                    for name, _ in rows:
                        nodes = graph.dAllGraph[name]
                        for node in nodes.values():
                            if not isinstance(node, dict):
                                continue
                            for line, action_index in node.get("<rules>", {}).items():
                                for rule_id in nodes[action_index]:
                                    _, action_option, _, kind, _, *fields = graph.dRule[rule_id]
                                    if kind == "-":
                                        identifiers[rule_id] = [
                                            line, action_option or "notype", graph.dURL.get(fields[-1], ""),
                                        ]
                else:
                    for _, _, line, rule_id, _, actions in rows:
                        reports = [action for action in actions if action[1] == "-"]
                        if reports:
                            identifiers[rule_id] = [line, option or "notype", reports[0][-1]]
        metadata = {"version": engine.version, "colors": option_module.getOptionsColors("Python"),
                    "rules": identifiers}
        args.legacy.write_text(
            json.dumps(metadata, ensure_ascii=False, separators=(",", ":")) + "\n",
            encoding="utf-8",
        )
    if args.inflections:
        verbs = importlib.import_module("grammalecte.fr.conj_data")
        nouns = importlib.import_module("grammalecte.fr.mfsp_data")
        phonetic = importlib.import_module("grammalecte.fr.phonet_data")
        inflections = {
            "verbs": {lemma: data[1] for lemma, data in verbs.dVerb.items()},
            "tags": verbs.lTags,
            "derived_nouns": verbs.dVerbNames,
            "phonetic_groups": phonetic.lSet,
            "phonetic_ids": phonetic.dWord,
            "phonetic_readings": phonetic.dMorph,
            "patterns": verbs.dPatternConj,
            "plurals": {word: nouns.lTagMiscPlur[code].split("|") for word, code in nouns.dMiscPlur.items()},
            "feminine": {
                word: [forms.split("|") for forms in nouns.lTagFemForm[code].split("/")]
                for word, code in nouns.dMasForm.items()
            },
        }
        args.inflections.write_text(
            json.dumps(inflections, ensure_ascii=False, separators=(",", ":")) + "\n",
            encoding="utf-8",
        )
    reports = set()
    effects = Counter()
    for graph in output:
        for node in graph["nodes"]:
            for group in node["groups"]:
                for step in group:
                    action = step["action"]
                    effects[action["kind"]] += 1
                    if action["kind"] == "report":
                        reports.add(action["id"])
    print(len(reports), "diagnostic rules", dict(effects))


if __name__ == "__main__":
    main()
