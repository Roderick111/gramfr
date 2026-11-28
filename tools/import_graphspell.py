"""Convert Grammalecte's generated fr-allvars.json to Gramfr's embedded data."""
import argparse
import importlib
import json
import re
import struct
import sys
from pathlib import Path


def tokenizer_pattern(source):
    source = source.replace(r"(?!_)[\w\u0300-\u036f]", r"[\p{L}\p{N}\u0300-\u036f]")
    source = source.replace("[][", r"[\]\[").replace(r"\'", "'")
    return re.sub(r"\\(?:u([0-9a-fA-F]{4})|U([0-9a-fA-F]{8}))",
                  lambda match: r"\x{" + (match[1] or match[2]) + "}", source)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("dictionary", type=Path)
    parser.add_argument("destination", type=Path)
    parser.add_argument("--build-directory", type=Path)
    args = parser.parse_args()
    source = json.loads(args.dictionary.read_text(encoding="utf-8"))
    if source["sHeader"] != "/grammalecte-fsa/" or source["cStemming"] != "S":
        parser.error("expected a suffix-stemmed Graphspell FSA")
    graph = source["lByDic"]
    if len(graph) % 2 or not 1 <= source["nBytesArc"] <= 4:
        parser.error("unsupported graph layout")
    metadata = {
        "characters": source["nChar"],
        "arc_bytes": source["nBytesArc"],
        "values": source["lArcVal"],
    }
    args.destination.mkdir(parents=True, exist_ok=True)
    (args.destination / "graphspell-values.json").write_text(
        json.dumps(metadata, ensure_ascii=False, separators=(",", ":")) + "\n",
        encoding="utf-8",
    )
    (args.destination / "graphspell-arcs.bin").write_bytes(
        struct.pack(f"<{len(graph)}I", *graph)
    )
    if args.build_directory:
        sys.path.insert(0, str(args.build_directory.resolve()))
        letters = importlib.import_module("grammalecte.graphspell.char_player")
        transforms = importlib.import_module("grammalecte.graphspell.str_transform")
        french = importlib.import_module("grammalecte.graphspell.lexgraph_fr")
        tokenizer = importlib.import_module("grammalecte.graphspell.tokenizer")
        data = {
            "neighbors": letters.d1to1,
            "single": letters.d1toX,
            "pair": letters.d2toX,
            "final_single": letters.dFinal1,
            "final_pair": letters.dFinal2,
            "distance": letters.dDistanceBetweenChars,
            "vowels": "".join(sorted(letters.aVowel)),
            "consonants": "".join(sorted(letters.aConsonant)),
            "bigrams": sorted(set(source["l2grams"])),
            "suggestions": french.dSugg,
            "normalization": {chr(k): v for k, v in transforms._xTransCharsForSpelling.items()},
            "simplification": {chr(k): v for k, v in transforms._xTransCharsForSimplification.items()},
            "exponents": {chr(k): v for k, v in transforms._xTransNumbersToExponent.items()},
            "prefix": french._zElidedPrefix.pattern,
            "suffix": french._zCompoundWord.pattern,
            "tokenizer": "(?i)" + "|".join(
                tokenizer_pattern(pattern)
                for pattern in tokenizer._PATTERNS["fr"]
            ),
        }
        (args.destination / "graphspell-spelling.json").write_text(
            json.dumps(data, ensure_ascii=False, separators=(",", ":")) + "\n",
            encoding="utf-8",
        )


if __name__ == "__main__":
    main()
