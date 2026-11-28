"""Export the default Grammalecte paragraph and sentence regex program."""
import argparse
import ast
import importlib
import json
import re
import sys
from pathlib import Path
from re import _constants as op, _parser

from rule_conditions import Unsupported, callback, expression


def codepoint(value):
    return rf"\x{{{value:x}}}"


class Pattern:
    def __init__(self, source, *, prefer_longer=False):
        self.prefer_longer = prefer_longer
        self.assertions = []
        self.references = []
        self.groups = {}
        self.parsed = _parser.parse(source, 0)
        self.flags = self.parsed.state.flags

    def flags_prefix(self, flags):
        return "".join(name for bit, name in [
            (re.I, "i"), (re.M, "m"), (re.S, "s"),
        ] if flags & bit)

    def emit(self, pattern, flags, assertions=True):
        fragments = []
        for operator, arg in pattern:
            if operator == op.LITERAL:
                fragment = codepoint(arg)
            elif operator == op.NOT_LITERAL:
                fragment = "[^" + codepoint(arg) + "]"
            elif operator == op.RANGE:
                fragment = "-".join(map(codepoint, arg))
            elif operator == op.IN:
                inverse = bool(arg and arg[0][0] == op.NEGATE)
                fragment = "[" + ("^" if inverse else "") + self.emit(arg[inverse:], flags, False) + "]"
            elif operator == op.CATEGORY:
                fragment = {
                    op.CATEGORY_DIGIT: r"\d", op.CATEGORY_NOT_DIGIT: r"\D",
                    op.CATEGORY_SPACE: r"\s", op.CATEGORY_NOT_SPACE: r"\S",
                    op.CATEGORY_WORD: r"\w", op.CATEGORY_NOT_WORD: r"\W",
                }[arg]
            elif operator == op.ANY:
                fragment = "."
            elif operator == op.AT:
                fragment = {
                    op.AT_BEGINNING: "^", op.AT_BEGINNING_STRING: r"\A",
                    op.AT_END: "$", op.AT_END_STRING: r"\z",
                    op.AT_BOUNDARY: r"\b", op.AT_NON_BOUNDARY: r"\B",
                }[arg]
            elif operator == op.BRANCH:
                branches = arg[1]
                if self.prefer_longer:
                    branches = sorted(branches, key=lambda branch: branch.getwidth(), reverse=True)
                fragment = "(?:" + "|".join(self.emit(x, flags, assertions) for x in branches) + ")"
            elif operator == op.SUBPATTERN:
                group, added, removed, body = arg
                next_flags = (flags | added) & ~removed
                fragment = self.emit(body, next_flags, assertions)
                if group:
                    self.groups[group] = fragment
                    fragment = f"(?P<g{group}>{fragment})"
                if added or removed:
                    on = self.flags_prefix(added)
                    off = self.flags_prefix(removed)
                    fragment = "(?" + on + ("-" + off if off else "") + ":" + fragment + ")"
            elif operator in (op.MAX_REPEAT, op.MIN_REPEAT):
                minimum, maximum, body = arg
                count = f"{{{minimum},{'' if maximum == op.MAXREPEAT else maximum}}}"
                fragment = "(?:" + self.emit(body, flags, assertions) + ")" + count
                if operator == op.MIN_REPEAT:
                    fragment += "?"
            elif operator in (op.ASSERT, op.ASSERT_NOT) and assertions:
                direction, body = arg
                capture = f"a{len(self.assertions)}"
                before = direction < 0
                pattern = self.emit(body, flags, False)
                prefix = self.flags_prefix(flags)
                pattern = (f"(?{prefix})" if prefix else "") + (
                    f"(?:{pattern})\\z" if before else f"\\A(?:{pattern})"
                )
                self.assertions.append({
                    "capture": capture, "pattern": pattern, "before": before,
                    "positive": operator == op.ASSERT,
                    "width": body.getwidth()[0] if before else None,
                })
                fragment = f"(?P<{capture}>)"
            elif operator == op.GROUPREF and assertions and arg in self.groups:
                capture = f"r{len(self.references)}"
                body = self.groups[arg]
                if "(?P<" in body:
                    raise Unsupported("nested capture in a backreference")
                self.references.append({
                    "capture": capture, "group": f"g{arg}", "ignore_case": bool(flags & re.I),
                })
                fragment = f"(?P<{capture}>{body})"
            else:
                raise Unsupported(f"regex opcode {operator}")
            fragments.append(fragment)
        return "".join(fragments)

    def export(self):
        flags = self.flags_prefix(self.flags)
        pattern = self.emit(self.parsed, self.flags)
        return {
            "pattern": (f"(?{flags})" if flags else "") + pattern,
            "assertions": self.assertions, "references": self.references,
        }


def call(node, value):
    return isinstance(node, ast.Call) and ast.unparse(node.func) == value and not node.keywords


def constant(node):
    if node is None:
        return None
    try:
        return ast.literal_eval(node)
    except (ValueError, TypeError, SyntaxError) as error:
        raise Unsupported("nonconstant argument") from error


def capture(node, method):
    if call(node, "m." + method) and len(node.args) <= 1:
        return constant(node.args[0]) if node.args else 0
    raise Unsupported("capture index")


def text(node):
    if call(node, "m.group"):
        return expression("group", index=capture(node, "group"))
    if isinstance(node, ast.Name) and node.id == "sCountry":
        return expression("literal", value="FR")
    if isinstance(node, ast.Constant) and isinstance(node.value, str):
        return expression("literal", value=node.value)
    if isinstance(node, ast.BinOp) and isinstance(node.op, ast.Add):
        return expression("concat", left=text(node.left), right=text(node.right))
    if isinstance(node, ast.Subscript):
        if isinstance(node.value, ast.Name) and node.value.id in {"sSentence", "sSentence0"}:
            if not isinstance(node.slice, ast.Slice) or node.slice.step is not None:
                raise Unsupported("context slice")
            if node.slice.lower is None:
                return expression("context", before=True, index=capture(node.slice.upper, "start"), original=node.value.id == "sSentence0")
            if node.slice.upper is None:
                return expression("context", before=False, index=capture(node.slice.lower, "end"), original=node.value.id == "sSentence0")
        elif isinstance(node.slice, ast.Slice) and node.slice.step is None:
            return expression("slice", value=text(node.value), start=constant(node.slice.lower), end=constant(node.slice.upper))
        else:
            index = constant(node.slice)
            if isinstance(index, int):
                return expression("slice", value=text(node.value), start=index, end=index + 1 if index != -1 else None)
    if isinstance(node, ast.Call) and not node.keywords:
        args = node.args
        if isinstance(node.func, ast.Attribute):
            method = node.func.attr
            if method in {"upper", "lower", "capitalize"} and not args:
                return expression("case", value=text(node.func.value), method=method)
            if method == "replace" and len(args) == 2:
                return expression("replace", value=text(node.func.value), old=constant(args[0]), new=constant(args[1]))
            if method == "rstrip" and len(args) <= 1:
                return expression("strip_end", value=text(node.func.value), chars=constant(args[0]) if args else None)
        if call(node, "normalizeInclusiveWriting") and len(args) == 1:
            return expression("inclusive", value=text(args[0]))
        if call(node, "formatNumber") and 1 <= len(args) <= 2:
            return expression("number", value=text(args[0]), unit=constant(args[1]) if len(args) == 2 else False)
        if call(node, "formatNF") and len(args) == 1:
            return expression("standard", value=text(args[0]))
        if call(node, "undoLigature") and len(args) == 1:
            return expression("undo_ligature", value=text(args[0]))
    raise Unsupported("text callback")


def pattern(node):
    return Pattern(constant(node), prefer_longer=True).export()


def predicate(node):
    if isinstance(node, ast.BoolOp):
        return expression("all" if isinstance(node.op, ast.And) else "any", items=[predicate(x) for x in node.values])
    if isinstance(node, ast.UnaryOp) and isinstance(node.op, ast.Not):
        return expression("not", item=predicate(node.operand))
    if isinstance(node, ast.Name) and node.id == "bCondMemo":
        return expression("memo")
    if isinstance(node, ast.Compare) and len(node.ops) == 1:
        right = node.comparators[0]
        op_type = type(node.ops[0])
        if isinstance(node.left, ast.Call) and isinstance(node.left.func, ast.Attribute) and node.left.func.attr == "__len__":
            return expression("length", value=text(node.left.func.value), count=constant(right), comparison={ast.Eq: "equal", ast.Gt: "greater", ast.Lt: "less"}[op_type])
        if op_type in {ast.Eq, ast.NotEq}:
            comparison = expression("equal", left=text(node.left), right=text(right))
            return expression("not", item=comparison) if op_type == ast.NotEq else comparison
    if not isinstance(node, ast.Call) or node.keywords:
        raise Unsupported("conditional expression")
    args = node.args
    if call(node, "option"):
        return expression("option", name=constant(args[0]))
    if call(node, "_oSpellChecker.isValid"):
        return expression("valid", value=text(args[0]))
    if call(node, "mbUnit"):
        return expression("unit", value=text(args[0]))
    if call(node, "checkDate"):
        return expression("date", day=text(args[0]), month=text(args[1]), year=text(args[2]))
    if call(node, "look") or call(node, "re.search"):
        value, test = args if call(node, "look") else reversed(args)
        return expression("search", value=text(value), pattern=pattern(test))
    if call(node, "morph") or call(node, "analyse"):
        if call(node, "analyse"):
            value, positive, *negative = args
            target = text(value)
        else:
            _, value, positive, *negative = args
            if isinstance(value, ast.Tuple):
                target = text(value.elts[1])
            elif call(value, "nextword1") or call(value, "prevword1"):
                after = call(value, "nextword1")
                target = expression("neighbor", after=after, index=capture(value.args[1], "end" if after else "start"))
            else:
                raise Unsupported("morphology target")
        return expression("morph", value=target, positive=pattern(positive), negative=pattern(negative[0]) if negative else None)
    if isinstance(node.func, ast.Attribute):
        method = node.func.attr
        if method in {"isdigit", "isupper", "isalpha", "istitle"} and not args:
            return expression("test", value=text(node.func.value), method=method, argument="")
        if method in {"startswith", "endswith"} and len(args) == 1:
            return expression("test", value=text(node.func.value), method=method, argument=constant(args[0]))
    raise Unsupported("predicate callback")


TYPOGRAPHY = set("tab esp typo apos maj nbsp unit liga nf num tu eleu eepi mapos poncfin minis chim".split())
STYLE = set("redon1 redon2 bs pleo".split())


def compile_rule(row, option, functions):
    source, case, _, identifier, priority, actions = row
    result = []
    unknown_memo = False
    for condition, kind, replacement, *args in actions:
        condition_data = callback(functions, condition, predicate) if condition else None
        if condition and (condition_data is None or (unknown_memo and '"kind": "memo"' in json.dumps(condition_data))):
            if kind == ">":
                break
            unknown_memo = True
            result.append({"kind": "unknown_memo"})
            continue
        unknown_memo = False
        dynamic = callback(functions, replacement[1:], text) if replacement.startswith("=") else None
        if kind == ">":
            result.append({"kind": "gate", "test": condition_data})
        elif kind in {"-", "~"} and (not replacement.startswith("=") or dynamic is not None):
            index = args[0]
            item = {"kind": "report" if kind == "-" else "rewrite", "test": condition_data, "group": index, "template": replacement, "dynamic": dynamic}
            if kind == "-":
                if args[1].startswith("="):
                    raise Unsupported("dynamic diagnostic message")
                item["message"] = args[1]
            result.append(item)
        else:
            result.append({"kind": "memo", "test": condition_data})
    while result and result[-1]["kind"] in {"gate", "memo", "unknown_memo"}:
        result.pop()
    if not result:
        return None
    category = "typography" if option in TYPOGRAPHY or identifier.startswith("eepi_") else (
        "style" if option in STYLE or identifier == "doublon" else "grammar"
    )
    return {
        "id": identifier, "category": category, "priority": priority, "case": case, "option": option or "",
        "pattern": Pattern(source).export(), "actions": result,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("build_directory", type=Path)
    parser.add_argument("destination", type=Path)
    parser.add_argument("--formatter", type=Path)
    args = parser.parse_args()
    sys.path.insert(0, str(args.build_directory.resolve()))
    rules = importlib.import_module("grammalecte.fr.gc_rules")
    functions = importlib.import_module("grammalecte.fr.gc_functions")
    options = importlib.import_module("grammalecte.fr.gc_options").getDefaultOptions("Python")
    program = {"options": options, "paragraph": [], "sentence": [], "sentence_late": []}
    for phase, groups in [("paragraph", rules.lParagraphRules), ("sentence", rules.lSentenceRules)]:
        after_graph = 0
        for option, rows in groups:
            if option == "@@@@":
                after_graph += sum(options.get(name, True) for name, _ in rows)
                continue
            for row in rows:
                try:
                    rule = compile_rule(row, option, functions)
                    if rule:
                        if phase == "sentence" and any(action["kind"] == "rewrite" for action in rule["actions"]):
                            raise Unsupported("sentence regex rewrite")
                        program["sentence_late" if after_graph else phase].append(rule)
                except (Unsupported, KeyError) as error:
                    print(f"Skipped {row[3]}: {error}", file=sys.stderr)
    args.destination.write_text(json.dumps(program, ensure_ascii=False, separators=(",", ":")) + "\n", encoding="utf-8")
    if args.formatter:
        formatter = importlib.import_module("grammalecte.fr.textformatter")
        substitutions = [
            {"pattern": Pattern(pattern).export(), "replacement": replacement}
            for option, enabled in formatter.dDefaultOptions.items()
            if enabled
            for pattern, replacement in formatter.dReplTable[option]
        ]
        args.formatter.write_text(json.dumps(substitutions, ensure_ascii=False, separators=(",", ":")) + "\n", encoding="utf-8")
    for phase in ("paragraph", "sentence", "sentence_late"):
        entries = program[phase]
        print(phase, len(entries), "rules,", sum(any(action["kind"] == "report" for action in rule["actions"]) for rule in entries), "diagnostic rules")


if __name__ == "__main__":
    main()
