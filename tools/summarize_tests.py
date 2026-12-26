#!/usr/bin/env python3
"""Summarizes JUnit XML results across modules and fails on any failure/error/skip."""
import glob
import sys
import xml.etree.ElementTree as ET

MIN_TESTS = 30


def main():
    files = sorted(glob.glob("mc-ai-*/build/test-results/test/TEST-*.xml"))
    if not files:
        print("FAIL: no JUnit XML results found")
        sys.exit(1)
    total = failures = errors = skipped = 0
    for path in files:
        root = ET.parse(path).getroot()
        suite = root if root.tag == "testsuite" else root.find("testsuite")
        t = int(suite.attrib.get("tests", 0))
        f = int(suite.attrib.get("failures", 0))
        e = int(suite.attrib.get("errors", 0))
        s = int(suite.attrib.get("skipped", 0))
        total += t
        failures += f
        errors += e
        skipped += s
        print(f"{suite.attrib.get('name')}: tests={t} failures={f} errors={e} skipped={s}")
    print(f"TOTAL: tests={total} failures={failures} errors={errors} skipped={skipped}")
    if failures or errors or skipped:
        print("FAIL: some tests failed, errored or were skipped")
        sys.exit(1)
    if total < MIN_TESTS:
        print(f"FAIL: expected at least {MIN_TESTS} tests, found {total}")
        sys.exit(1)
    print("ALL JUNIT TESTS PASSED")


if __name__ == "__main__":
    main()
