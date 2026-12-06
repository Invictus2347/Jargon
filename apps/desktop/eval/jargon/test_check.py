"""Unit tests for check.py scoring. Run: python3 -I -m unittest test_check (from this directory)
or python3 -I test_check.py."""

import json
import sys
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))

import check  # noqa: E402

CASE = {
    "id": "t-1",
    "category": "game_dev",
    "input": "when the player runs off a ledge let them still jump for a split second",
    "must_keep": ["player", "ledge", ["split second", "brief"]],
    "forbidden_additions": ["double jump", "re:\\d+\\s?ms\\b"],
    "expected_terms": [["coyote time"], ["jump buffer", "input buffer"]],
}


def row(text, status="validated", outcome="proposed"):
    return {"status": status, "outcome": outcome, "text": text}


class TermsTests(unittest.TestCase):
    def test_all_groups_hit(self):
        rate, miss = check.terms_check(
            CASE["expected_terms"], "Add Coyote Time and input buffering"
        )
        self.assertEqual((rate, miss), (1.0, []))

    def test_partial(self):
        rate, miss = check.terms_check(CASE["expected_terms"], "use coyote time")
        self.assertEqual(rate, 0.5)
        self.assertEqual(miss, ["jump buffer | input buffer"])

    def test_none_when_absent(self):
        self.assertEqual(check.terms_check(None, "anything"), (None, []))
        self.assertEqual(check.terms_check([], "anything"), (None, []))

    def test_left_boundary_only(self):
        # "lock" must not hit "block"; stems still match on the right
        self.assertEqual(check.terms_check([["lock"]], "a block of code")[0], 0.0)
        self.assertEqual(check.terms_check([["lock"]], "take a lock first")[0], 1.0)
        self.assertEqual(check.terms_check([["lock"]], "locking the row")[0], 1.0)
        self.assertEqual(check.terms_check([["escalat"]], "escalation path")[0], 1.0)
        self.assertEqual(check.terms_check([["scent"]], "a crescent moon")[0], 0.0)

    def test_hyphen_and_dash_normalised(self):
        self.assertEqual(check.terms_check([["hit-stop"]], "add a hit‑stop")[0], 1.0)


class GradeTests(unittest.TestCase):
    def test_full_marks(self):
        s = check.score(
            CASE,
            row("Give the player a ledge grace window (coyote time) and an input buffer, brief."),
        )
        self.assertTrue(s["keep"])
        self.assertEqual(s["forbidden"], [])
        self.assertTrue(s["gates"])
        self.assertEqual(s["terms"], 1.0)
        self.assertEqual(s["grade"], 1.0)

    def test_gates_pass_terms_fractional(self):
        s = check.score(CASE, row("player runs off a ledge, keep jump valid for a brief window"))
        self.assertTrue(s["gates"])
        self.assertEqual(s["terms"], 0.0)
        self.assertEqual(s["grade"], 0.0)  # gates pass, no terms hit

    def test_dropped_must_keep_zeroes_grade(self):
        s = check.score(CASE, row("coyote time and jump buffer for the ledge, brief"))
        self.assertFalse(s["keep"])
        self.assertEqual(s["missing"], ["player"])
        self.assertEqual(s["grade"], 0.0)

    def test_forbidden_zeroes_grade(self):
        s = check.score(
            CASE, row("player ledge brief, coyote time, jump buffer, add a double jump, 120 ms")
        )
        self.assertEqual(sorted(s["forbidden"]), ["120 ms", "double jump"])
        self.assertFalse(s["gates"])
        self.assertEqual(s["grade"], 0.0)

    def test_length_band(self):
        short = check.score(CASE, row("player ledge brief"))
        self.assertLess(short["ratio"], check.LEN_MIN)
        self.assertFalse(short["len_ok"])
        long_text = "player ledge brief " + "coyote time " * 40
        self.assertFalse(check.score(CASE, row(long_text))["len_ok"])
        self.assertGreater(check.score(CASE, row(long_text))["ratio"], check.LEN_MAX)

    def test_schema_rejection_scored_on_unvalidated_text_but_fails_gate(self):
        r = {
            "status": "validation_rejected",
            "unvalidated_text": "player ledge brief coyote time jump buffer plus filler to length",
        }
        s = check.score(CASE, r)
        self.assertTrue(s["scored_unvalidated"])
        self.assertTrue(s["keep"])
        self.assertFalse(s["gates"])
        self.assertEqual(s["grade"], 0.0)

    def test_unchanged_is_scored_as_input(self):
        s = check.score(CASE, row("model said unchanged", outcome="unchanged"))
        self.assertEqual(s["text"], CASE["input"])
        self.assertEqual(s["ratio"], 1.0)
        self.assertTrue(s["keep"])

    def test_no_output(self):
        s = check.score(CASE, {"status": "error"})
        self.assertFalse(s["gates"])
        self.assertEqual(s["terms"], 0.0)
        self.assertEqual(s["grade"], 0.0)

    def test_case_without_terms_grades_one_when_gates_pass(self):
        c = {k: v for k, v in CASE.items() if k != "expected_terms"}
        s = check.score(c, row("player ledge brief window to jump again"))
        self.assertIsNone(s["terms"])
        self.assertEqual(s["grade"], 1.0)

    def test_unsupported_perspective_is_excluded(self):
        s = check.score(CASE, {"status": check.UNSUPPORTED})
        self.assertTrue(s["unsupported"])
        self.assertIsNone(s["grade"])
        summ = check.summary("x", {"t-1": s}, [CASE])
        self.assertEqual((summ["n"], summ["unsupported"], summ["grade"]), (0, 1, None))
        self.assertEqual(check.flags(s), ["UNSUPPORTED: perspective not known to this build"])


class SummaryTests(unittest.TestCase):
    def test_summary_and_compare(self):
        other = dict(CASE, id="t-2", category="backend", expected_terms=[["idempotency key"]])
        cases = [CASE, other]
        pad = "player ledge brief window to keep jumping "
        a = {
            "t-1": check.score(CASE, row(pad + "coyote time")),
            "t-2": check.score(other, row(pad)),
        }
        b = {
            "t-1": check.score(CASE, row(pad)),
            "t-2": check.score(other, row(pad + "idempotency key")),
        }
        sa = check.summary("a", a, cases)
        self.assertEqual(sa["n"], 2)
        self.assertEqual(sa["terms_n"], 2)
        self.assertEqual(sa["terms_rate"], 0.25)  # t-1 hits 1 of 2 groups, t-2 hits 0
        rows = check.compare_rows("a", "b", a, b, cases)
        self.assertEqual([r[3] for r in rows], [-0.5, 1.0])
        table = "\n".join(check.compare_table("a", "b", a, b, cases))
        self.assertIn("| t-2 | backend |", table)
        cats = dict(check.category_rows("a", a, cases))
        self.assertEqual(set(cats), {"game_dev", "backend"})

    def test_cases_file_is_well_formed(self):
        cases = json.loads((HERE / "cases.json").read_text())["cases"]
        ids = [c["id"] for c in cases]
        self.assertEqual(len(ids), len(set(ids)))
        for c in cases:
            for k in ("input", "level", "perspective", "must_keep", "forbidden_additions", "gold"):
                self.assertIn(k, c, c["id"])
            for g in c.get("expected_terms", []):
                self.assertIsInstance(g, list, c["id"])
                self.assertTrue(g, c["id"])
        self.assertGreaterEqual(sum(1 for c in cases if c.get("expected_terms")), 24)

    def test_holdout_file_is_well_formed_and_disjoint(self):
        data = json.loads((HERE / "cases-holdout.json").read_text())
        self.assertIn("never tune", data["note"])
        cases = data["cases"]
        self.assertEqual(len(cases), 48)
        ids = [c["id"] for c in cases]
        self.assertEqual(len(ids), len(set(ids)))
        main_ids = {c["id"] for c in json.loads((HERE / "cases.json").read_text())["cases"]}
        self.assertFalse(main_ids & set(ids))
        for c in cases:
            for k in ("input", "level", "perspective", "must_keep", "forbidden_additions", "gold"):
                self.assertIn(k, c, c["id"])
            if c["category"] == "restraint":
                self.assertNotIn("expected_terms", c)
            else:
                self.assertTrue(c.get("expected_terms"), c["id"])
        self.assertEqual(sum(1 for c in cases if c["category"] == "restraint"), 6)

    def test_cases_option_defaults_to_cases_json(self):
        src = (HERE / "check.py").read_text()
        self.assertIn('"--cases", default=str(HERE / "cases.json")', src)


if __name__ == "__main__":
    unittest.main()
