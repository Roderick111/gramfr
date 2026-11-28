"""Translate supported Grammalecte callbacks into the native rule schema."""
import ast
import inspect
import re
from functools import lru_cache


class Unsupported(ValueError):
    pass


def expression(kind, **fields):
    return {"kind": kind, **fields}


def literal(node):
    if node is None:
        return None
    try:
        return ast.literal_eval(node)
    except (ValueError, TypeError, SyntaxError) as error:
        raise Unsupported("expected literal") from error


def regex(node, default=""):
    pattern = default if node is None else literal(node)
    if not isinstance(pattern, str) or re.search(r"\\[1-9Z]|\(\?(?:[=!<]|P=)", pattern):
        raise Unsupported("incompatible regex")
    return pattern


def optional_regex(node):
    return "" if literal(node) is None else regex(node)


def name(node, expected):
    return isinstance(node, ast.Name) and node.id == expected


def index(node):
    if isinstance(node, ast.Name):
        if node.id == "nTokenOffset":
            return "first", -1
        if node.id == "nLastToken":
            return "last", 0
    if isinstance(node, ast.BinOp) and isinstance(node.op, (ast.Add, ast.Sub)):
        try:
            anchor, offset = index(node.left)
            return anchor, offset + literal(node.right) * (-1 if isinstance(node.op, ast.Sub) else 1)
        except Unsupported:
            if isinstance(node.op, ast.Add):
                anchor, offset = index(node.right)
                return anchor, offset + literal(node.left)
            raise
    raise Unsupported("token index")


def token(node):
    clamp = False
    if isinstance(node, ast.Subscript) and name(node.value, "lToken"):
        ref = node.slice
    elif isinstance(node, ast.Call) and name(node.func, "g_token") and len(node.args) == 2:
        if not name(node.args[0], "lToken"):
            raise Unsupported("token list")
        ref, clamp = node.args[1], True
    else:
        raise Unsupported("token reference")
    anchor, offset = index(ref)
    return {"anchor": anchor, "offset": offset, "clamp": clamp}


def text(node):
    if name(node, "_sAppContext"):
        return expression("literal", value="Python")
    if name(node, "sCountry"):
        return expression("literal", value="FR")
    if isinstance(node, ast.BinOp) and isinstance(node.op, ast.Add):
        return expression("concat", parts=[text(node.left), text(node.right)])
    if isinstance(node, ast.Subscript):
        if isinstance(node.slice, ast.Slice) and node.slice.step is None:
            return expression("slice", value=text(node.value), start=literal(node.slice.lower), end=literal(node.slice.upper))
        if isinstance(node.slice, ast.Constant) and node.slice.value == "sValue":
            return expression("token", token=token(node.value))
    if isinstance(node, ast.Call) and isinstance(node.func, ast.Name) and not node.keywords:
        function, args = node.func.id, node.args
        if function == "suggVerbInfi" and len(args) == 1:
            return expression("infinitive", value=text(args[0]))
        if function == "suggVerb" and len(args) >= 2:
            result = expression("conjugate", value=text(args[0]), person=text(args[1]), compound=literal(args[2]) if len(args) >= 3 else False)
            if len(args) > 3:
                if not isinstance(args[3], ast.Name) or result["compound"]:
                    raise Unsupported("extra compound suggestion")
                extra = ast.Call(func=args[3], args=args[4:] or args[:1], keywords=[])
                result = expression("suggestions", parts=[result, text(extra)])
            return result
        if function == "suggVerbFrom" and 2 <= len(args) <= 3:
            return expression("conjugate_from", lemma=text(args[0]), value=text(args[1]), person=text(args[2]) if len(args) == 3 else None)
        if function == "suggVerbTense" and len(args) == 3:
            return expression("tense", value=text(args[0]), tense=text(args[1]), person=text(args[2]))
        if function == "suggVerbImpe" and 1 <= len(args) <= 2:
            return expression("imperative", value=text(args[0]), compound=literal(args[1]) if len(args) == 2 else False)
        if function == "suggVerbPpas" and 1 <= len(args) <= 2:
            return expression("participle", value=text(args[0]), pattern=text(args[1]) if len(args) == 2 else None)
        if function == "suggVerbMode" and len(args) == 3:
            return expression("mode", value=text(args[0]), mode=text(args[1]), subject=text(args[2]))
        if function in {"suggPlur", "suggSing"} and 1 <= len(args) <= 2:
            return expression("nominal", value=text(args[0]), plural=function == "suggPlur", keep=literal(args[1]) if len(args) == 2 else function == "suggSing")
        if function in {"suggMasSing", "suggMasPlur", "suggFemSing", "suggFemPlur"} and 1 <= len(args) <= 2:
            flags = {"phonetic": False}
            if len(args) == 2:
                if isinstance(args[1], ast.Constant):
                    flags["phonetic"] = bool(literal(args[1]))
                else:
                    flags["phonetic_value"] = text(args[1])
            return expression("gender", value=text(args[0]), feminine="Fem" in function, plural="Plur" in function, **flags)
        if function == "g_suggAgree" and len(args) == 2:
            return expression("agree", destination=token(args[0]), reference=token(args[1]))
        if function == "suggAgree" and len(args) == 2:
            return expression("agree_word", value=text(args[0]), reference=text(args[1]))
        if function == "getDay" and len(args) == 3:
            return expression("weekday", day=text(args[0]), month=text(args[1]), year=text(args[2]))
        if function == "switchGender" and 1 <= len(args) <= 2:
            return expression("switch_gender", value=text(args[0]), plural=literal(args[1]) if len(args) == 2 else None)
        if function in {"switchPlural", "suggCeOrCet", "suggLesLa"} and len(args) == 1:
            kind = {"switchPlural": "switch_number", "suggCeOrCet": "demonstrative", "suggLesLa": "article"}[function]
            return expression(kind, value=text(args[0]))
        if function == "suggSimil" and 1 <= len(args) <= 4:
            return expression("similar", value=text(args[0]), pattern=optional_regex(args[1]) if len(args) > 1 else "", substitute=literal(args[2]) if len(args) > 2 else False, compound=literal(args[3]) if len(args) > 3 else False)
    if isinstance(node, ast.Call) and isinstance(node.func, ast.Attribute) and not node.keywords:
        if node.func.attr == "replace" and len(node.args) == 2:
            return expression("replace", value=text(node.func.value), old=literal(node.args[0]), new=literal(node.args[1]))
        if node.func.attr in {"lower", "capitalize"} and not node.args:
            return expression(node.func.attr, value=text(node.func.value))
    value = literal(node)
    if isinstance(value, str):
        return expression("literal", value=value)
    raise Unsupported("string value")


def morph_kwargs(arguments):
    return {
        "positive": regex(arguments[0]),
        "negative": regex(arguments[1]) if len(arguments) > 1 else "",
        "start": literal(arguments[2]) if len(arguments) > 2 else None,
        "end": literal(arguments[3]) if len(arguments) > 3 else None,
    }


def look(args):
    if not isinstance(args[0], ast.Subscript) or not isinstance(args[0].slice, ast.Slice):
        raise Unsupported("sentence context slice")
    value, bounds = args[0].value, args[0].slice
    if not (name(value, "sSentence") or name(value, "sSentence0")) or bounds.step is not None:
        raise Unsupported("sentence context")
    before = bounds.lower is None
    edge = bounds.upper if before else bounds.lower
    if not isinstance(edge, ast.Subscript) or literal(edge.slice) != ("nStart" if before else "nEnd"):
        raise Unsupported("sentence context boundary")
    if not before and bounds.upper is not None:
        raise Unsupported("sentence context end")
    return expression("look", token=token(edge.value), before=before, original=name(value, "sSentence0"), pattern=regex(args[1]))


def condition(node):
    if isinstance(node, ast.BoolOp):
        return expression("all" if isinstance(node.op, ast.And) else "any", items=[condition(x) for x in node.values])
    if isinstance(node, ast.UnaryOp) and isinstance(node.op, ast.Not):
        return expression("not", item=condition(node.operand))
    if isinstance(node, ast.Constant) and isinstance(node.value, bool):
        return expression("constant", value=node.value)
    if name(node, "bCondMemo"):
        return expression("memo")
    if (
        isinstance(node, ast.Compare) and len(node.ops) == 1 and isinstance(node.ops[0], ast.Gt)
        and isinstance(node.left, ast.Call) and isinstance(node.left.func, ast.Attribute)
        and node.left.func.attr == "__len__" and not node.left.args and not node.left.keywords
    ):
        return expression("length_above", value=text(node.left.func.value), minimum=literal(node.comparators[0]))
    if isinstance(node, ast.Compare) and len(node.ops) == 1 and isinstance(node.ops[0], (ast.Eq, ast.NotEq)):
        result = expression("equal", left=text(node.left), right=text(node.comparators[0]))
        return expression("not", item=result) if isinstance(node.ops[0], ast.NotEq) else result
    if not isinstance(node, ast.Call) or node.keywords:
        raise Unsupported("predicate")
    args = node.args
    if isinstance(node.func, ast.Name):
        function = node.func.id
        if function == "option" and len(args) == 1:
            return expression("option", name=literal(args[0]))
        if function in {"checkDate", "checkDay"} and len(args) == (4 if function == "checkDay" else 3):
            day, month, year = map(text, args[-3:])
            return expression("date", weekday=text(args[0]) if function == "checkDay" else None, day=day, month=month, year=year)
        if function == "look" and len(args) == 2:
            return look(args)
        if function in {"g_morph", "g_morph0", "g_morphVC"} and 2 <= len(args) <= 5:
            return expression("morph", token=token(args[0]), mode={"g_morph": "token", "g_morph0": "dictionary", "g_morphVC": "verb"}[function], **morph_kwargs(args[1:]))
        if function == "g_morphx" and 2 <= len(args) <= 3:
            return expression("morph", token=token(args[0]), mode="multi", **morph_kwargs(args[1:]))
        if function == "g_morph2" and 4 <= len(args) <= 6:
            return expression("morph_pair", left=token(args[0]), right=token(args[1]),
                              separator=literal(args[2]), positive=regex(args[3]),
                              negative=regex(args[4]) if len(args) > 4 else "",
                              store=literal(args[5]) if len(args) > 5 else True)
        if function == "g_value" and 2 <= len(args) <= 4:
            return expression("value", token=token(args[0]), values=literal(args[1]), start=literal(args[2]) if len(args) > 2 else None, end=literal(args[3]) if len(args) > 3 else None)
        if function == "g_space" and 3 <= len(args) <= 4:
            return expression("space", left=token(args[0]), right=token(args[1]), minimum=literal(args[2]), maximum=literal(args[3]) if len(args) > 3 else None)
        if function == "g_tag" and len(args) == 2:
            return expression("tag", token=token(args[0]), tag=literal(args[1]), position="on")
        if function in {"g_tagbefore", "g_tagafter"} and len(args) == 3 and name(args[1], "dTags"):
            return expression("tag", token=token(args[0]), tag=literal(args[2]), position="before" if function == "g_tagbefore" else "after")
        if function == "g_agreement" and 2 <= len(args) <= 3:
            return expression("agreement", left=token(args[0]), right=token(args[1]), need_adjective=literal(args[2]) if len(args) == 3 else True)
        if function == "apposition" and len(args) == 2:
            return expression("apposition", left=text(args[0]), right=text(args[1]))
        if function == "hasSimil" and 1 <= len(args) <= 2:
            return expression("has_similar", value=text(args[0]), pattern=optional_regex(args[1]) if len(args) == 2 else "")
        if function in {"hasFemForm", "hasMasForm"} and len(args) == 1:
            return expression("has_gender", value=text(args[0]), feminine=function == "hasFemForm")
        if function == "g_meta" and len(args) == 2:
            return expression("meta", token=token(args[0]), token_type=literal(args[1]))
        if function == "analyse" and 2 <= len(args) <= 3:
            return expression("analyse", value=text(args[0]), positive=regex(args[1]), negative=regex(args[2]) if len(args) == 3 else "")
    elif isinstance(node.func, ast.Attribute):
        method = node.func.attr
        if method in {"isupper", "islower", "istitle", "isdigit"} and not args:
            return expression("text_test", value=text(node.func.value), test=method, pattern="")
        if method in {"startswith", "endswith"} and len(args) == 1:
            return expression("text_test", value=text(node.func.value), test=method, pattern=literal(args[0]))
        if name(node.func.value, "re") and method == "search" and len(args) == 2:
            return expression("text_test", value=text(args[1]), test="regex", pattern=regex(args[0]))
        if name(node.func.value, "_oSpellChecker") and method == "isValid" and len(args) == 1:
            return expression("valid", value=text(args[0]))
    raise Unsupported("conditional callback")


def disambiguation(node):
    if isinstance(node, ast.BoolOp) and isinstance(node.op, ast.And):
        return [effect for item in node.values for effect in disambiguation(item)]
    if isinstance(node, ast.Call) and isinstance(node.func, ast.Name) and not node.keywords:
        args = node.args
        if node.func.id == "g_select" and 2 <= len(args) <= 3:
            return [expression("select", token=token(args[0]), positive=regex(args[1]), negative=regex(args[2]) if len(args) == 3 else "")]
        if node.func.id in {"g_define", "g_addmorph"} and len(args) == 2:
            fields = {"append": True} if node.func.id == "g_addmorph" else {}
            return [expression("define", token=token(args[0]), readings=literal(args[1]), **fields)]
        if node.func.id == "g_definefrom" and 1 <= len(args) <= 3:
            return [expression("define_from", token=token(args[0]), start=literal(args[1]) if len(args) > 1 else None, end=literal(args[2]) if len(args) == 3 else None)]
        if node.func.id == "g_rewrite" and 3 <= len(args) <= 4:
            use_regex = len(args) == 4 and literal(args[3])
            replacement = literal(args[2])
            if use_regex and "\\" in replacement:
                raise Unsupported("backreferences in morphology rewrites")
            pattern = regex(args[1]) if use_regex else literal(args[1])
            return [expression("rewrite_morphology", token=token(args[0]), pattern=pattern,
                               replacement=replacement, use_regex=use_regex)]
        if node.func.id == "g_setmeta" and len(args) == 2:
            return [expression("set_meta", token=token(args[0]), token_type=literal(args[1]))]
    raise Unsupported("disambiguation callback")


@lru_cache(maxsize=None)
def callback(functions, name, translator):
    try:
        function = ast.parse(inspect.getsource(getattr(functions, name))).body[0]
        if len(function.body) != 1 or not isinstance(function.body[0], ast.Return):
            return None
        return translator(function.body[0].value)
    except Unsupported:
        return None
