#!/usr/bin/python3 -I
"""Fail if the tests reach too few lines of the code. The tests themselves do not count.

coverage.py LINES PERCENT
"""

import re
import sys
from collections import defaultdict
from pathlib import Path

root = Path(__file__).resolve().parents[2]
reached = defaultdict(lambda: defaultdict(int))
with open(sys.argv[1], encoding="utf-8") as report:
    for entry in report:
        kind, _, value = entry.strip().partition(":")
        if kind == "SF":
            lines = reached[Path(value)]
        elif kind == "DA":
            number, count = map(int, value.split(",")[:2])
            lines[number] = max(lines[number], count)

table = []
for path, lines in reached.items():
    if not path.is_relative_to(root / "crates"):
        continue
    name = path.relative_to(root / "crates")
    if "tests" in name.parts or name.name == "tests.rs":
        continue
    # The tests of a file stand at its end.
    tests = re.search(r"^#\[cfg\(test\)\]\nmod \w+ \{", code := path.read_text(encoding="utf-8"), re.M)
    end = code.count("\n", 0, tests.start()) + 1 if tests else sys.maxsize
    counts = [count for number, count in lines.items() if number < end]
    if counts:
        missed = sorted(number for number, count in lines.items() if number < end and not count)
        table.append((len(missed), len(counts), str(name), missed))


def ranges(numbers):
    """Lines in a row as one part, such as 12-15."""
    parts = []
    for number in numbers:
        if parts and parts[-1][1] == number - 1:
            parts[-1][1] = number
        else:
            parts.append([number, number])
    return " ".join(str(start) if start == end else f"{start}-{end}" for start, end in parts)


missed, all_lines = sum(row[0] for row in table), sum(row[1] for row in table)
for count, size, name, numbers in sorted(table, reverse=True):
    if count:
        print(f"{100 - 100 * count / size:5.1f}%  {count:4} of {size:5} lines missing in {name}: {ranges(numbers)}")
percent = 100 - 100 * missed / all_lines
print(f"The tests reach {percent:.2f}% of {all_lines} lines.")
if percent < float(sys.argv[2]):
    sys.exit(f"They have to reach {sys.argv[2]}%.")
