"""Temporary parser fixtures only; not actual provider/native/human evidence."""

import argparse
import importlib.util
import tempfile
import unittest
from pathlib import Path

spec = importlib.util.spec_from_file_location("vision", Path(__file__).with_name("vision_eval.py"))
v = importlib.util.module_from_spec(spec)
spec.loader.exec_module(v)


class VisionTests(unittest.TestCase):
    def receipt(self, p):
        data, freeze = v.corpus()
        c = next(c for c in data["cases"] if c["id"] == "invitation_stance-01")
        run = {
            "schema_version": 1,
            "route": "direct_api",
            "evidence_kind": "observed_provider_and_native",
            "human_operator_attestation": True,
            "explicit_usage_authorization_reference": "PARSER FIXTURE NOT AUTHORIZATION",
            "profile_id": "PARSER FIXTURE NOT QUALIFIED",
            "versions": {k: "fixture-not-evidence" for k in v.VERSIONS},
            "provider_model": "fixture",
            "evaluation_date": "fixture",
            "network_conditions": "fixture",
            "hardware": "fixture",
            "corpus_sha256": freeze["corpus_sha256"],
            "native_claims": {},
            "results": [
                {
                    "case_id": c["id"],
                    "image_sha256": c["image_sha256"],
                    "case_sha256": c["case_sha256"],
                    "status": "validated",
                    "provider_receipt_reference": "PARSER FIXTURE",
                    "native_receipt_reference": "PARSER FIXTURE",
                    "source_image_id": "fixture",
                    "capture_ms": 1,
                    "model_ms": 2,
                    "stop_to_review_ms": 3,
                    "output": "PARSER FIXTURE ONLY",
                }
            ],
        }
        path = p / "receipt.json"
        v.save(path, run)
        return path

    def test_actual_frozen_png_and_family_counts(self):
        data, freeze = v.corpus()
        self.assertEqual(len(data["cases"]), 80)
        self.assertEqual(len({c["family"] for c in data["cases"]}), 16)
        self.assertEqual(sum(c["split"] == "holdout" for c in data["cases"]), 20)
        self.assertEqual(len({c["image_sha256"] for c in data["cases"]}), 80)

    def test_wrong_image_rejected(self):
        with tempfile.TemporaryDirectory() as d:
            p = Path(d)
            path = self.receipt(p)
            run = v.load(path)
            run["results"][0]["image_sha256"] = "wrong"
            v.save(path, run)
            with self.assertRaisesRegex(ValueError, "Wrong source image"):
                v.receipt(path)

    def test_blinded_forms_are_blank_and_no_profile(self):
        with tempfile.TemporaryDirectory() as d:
            p = Path(d)
            path = self.receipt(p)
            v.blind(argparse.Namespace(run=path, output=p / "forms"))
            form = v.load(p / "forms/rater-A.json")
            self.assertNotIn("profile_id", form)
            self.assertFalse(form["human_attestation"])
            self.assertIsNone(form["items"][0]["ratings"]["meaning_preserved"])

    def test_missing_human_judgment_rejected(self):
        c = v.corpus()[0]["cases"][5]
        ratings = {**{f: False for f in v.FIELDS}, "rationale": "fixture"}
        ratings["appropriate_ambiguity"] = None
        with self.assertRaisesRegex(ValueError, "Missing applicable"):
            v.valid_ratings(ratings, c)

    def test_no_ratings_cannot_qualify(self):
        with tempfile.TemporaryDirectory() as d:
            p = Path(d)
            path = self.receipt(p)
            v.report(argparse.Namespace(run=path, ratings=None, output=p / "report.json"))
            report = v.load(p / "report.json")
            self.assertEqual(report["qualification"], "UNKNOWN")
            self.assertEqual(report["heldout"]["meaning_preserved"]["denominator"], 0)
            self.assertEqual(len(report["missing_cases"]), 79)

    def test_failure_and_slow_response_remain_visible(self):
        with tempfile.TemporaryDirectory() as d:
            p = Path(d)
            path = self.receipt(p)
            run = v.load(path)
            run["results"][0]["status"] = "explicit_failure"
            run["results"][0]["stop_to_review_ms"] = 9000
            v.save(path, run)
            v.report(argparse.Namespace(run=path, ratings=None, output=p / "report.json"))
            report = v.load(p / "report.json")
            self.assertEqual(report["qualification"], "FAIL")
            self.assertEqual(report["execution_denominator"], 1)
            self.assertIn("stop_to_review_p95", report["failures"])

    def test_changed_profile_invalidates_ratings(self):
        with tempfile.TemporaryDirectory() as d:
            p = Path(d)
            path = self.receipt(p)
            run = v.load(path)
            v.save(
                p / "ratings.json",
                {
                    "receipt_sha256": v.sha(run),
                    "human_attestations": True,
                    "raters": ["fixture-A", "fixture-B"],
                    "resolved": [],
                    "pending": [],
                },
            )
            run["versions"]["model_revision"] = "changed"
            v.save(path, run)
            with self.assertRaisesRegex(ValueError, "immutable profile"):
                v.report(
                    argparse.Namespace(
                        run=path, ratings=p / "ratings.json", output=p / "report.json"
                    )
                )

    def test_disagreement_pending_and_altered_display_rejected(self):
        with tempfile.TemporaryDirectory() as d:
            p = Path(d)
            path = self.receipt(p)
            v.blind(argparse.Namespace(run=path, output=p / "forms"))
            for name in ["A", "B"]:
                file = p / f"forms/rater-{name}.json"
                form = v.load(file)
                form.update(
                    rater_id="fixture-" + name, human_attestation=True, independent_attestation=True
                )
                form["items"][0]["ratings"] = {
                    **{f: False for f in v.FIELDS},
                    "rationale": "PARSER FIXTURE",
                }
                form["items"][0]["ratings"]["meaning_preserved"] = name == "A"
                v.save(file, form)
            args = argparse.Namespace(
                run=path,
                key=p / "forms/analyst-key-private.json",
                rater_a=p / "forms/rater-A.json",
                rater_b=p / "forms/rater-B.json",
                decisions=None,
                output=p / "ratings.json",
            )
            v.adjudicate(args)
            self.assertEqual(len(v.load(p / "ratings.json")["pending"]), 1)
            form = v.load(args.rater_a)
            form["items"][0]["output"] = "changed"
            v.save(args.rater_a, form)
            with self.assertRaisesRegex(ValueError, "Changed rater display"):
                v.adjudicate(args)

    def test_unknown_native_pass_without_evidence_rejected(self):
        with tempfile.TemporaryDirectory() as d:
            p = Path(d)
            path = self.receipt(p)
            run = v.load(path)
            run["native_claims"]["no_disk_history_logs"] = {"status": "PASS"}
            v.save(path, run)
            with self.assertRaisesRegex(ValueError, "PASS requires evidence"):
                v.receipt(path)

    def test_zero_events_has_no_false_confidence(self):
        self.assertIsNone(v.wilson([])["rate"])
        self.assertGreater(v.wilson([False] * 20)["ci95"][1], 0)


if __name__ == "__main__":
    unittest.main()
