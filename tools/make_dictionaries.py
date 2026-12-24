"""Build the word lists in crates/mathcrab-app/dictionaries.

See the README there for the sources.

    python3 tools/make_dictionaries.py LISTS GERMAN

LISTS is a folder with us.txt, gb.txt, us35.txt and gb35.txt from ESDB, GERMAN
the file "words" of enz/german-wordlist.
"""

import gzip
import sys
from pathlib import Path

OUT = Path(__file__).parent.parent / "crates/mathcrab-app/dictionaries"


def words(path):
    lines = Path(path).read_text(encoding="utf-8").splitlines()
    return {line.strip() for line in lines if line.strip()}


def write(name, lines):
    text = "\n".join(lines) + "\n"
    (OUT / name).write_bytes(gzip.compress(text.encode(), 9, mtime=0))


def by_bytes(entries):
    return sorted(entries, key=str.encode)


def main(lists, german):
    lists = Path(lists)
    us, gb = words(lists / "us.txt"), words(lists / "gb.txt")
    common = words(lists / "us35.txt") | words(lists / "gb35.txt")
    every = us | gb

    def line(word):
        marks = "" if word in us and word in gb else "\t<" if word in us else "\t>"
        return word + marks + ("\t*" if word in common else "")

    # The program accepts the possessive of every word.
    kept = (w for w in every if not (w.endswith("'s") and w[:-2] in every))
    write("en.txt.gz", [line(word) for word in by_bytes(kept)])
    write("de.txt.gz", by_bytes(words(german)))


if __name__ == "__main__":
    main(*sys.argv[1:])
